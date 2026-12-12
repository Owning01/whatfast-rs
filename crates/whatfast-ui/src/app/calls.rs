//! Las llamadas: el audio, el video y sus controles.

use super::*;

impl Whatfast {
    /// Places a call to the selected conversation, with video when asked.
    pub(crate) fn call_place(&mut self, chat_id: String, video: bool) {
        if self.store.call.is_some() {
            return;
        }
        // Video needs the encoder and the decoder of this machine: without
        // them the call goes out as a voice call instead of failing late.
        let video = video && crate::call_video::ffmpeg().is_some();
        // The sidecar calls the transport jid: the local id of a chat is not
        // always the address that WhatsApp routes the call through.
        let transport = self
            .store
            .chat(&chat_id)
            .map(|chat| chat.transport_jid.clone())
            .filter(|jid| !jid.is_empty())
            .unwrap_or_else(|| chat_id.clone());
        self.store.call = Some(whatfast_model::model::CallState {
            chat_id: chat_id.clone(),
            phase: "placing".into(),
            video,
            ..whatfast_model::model::CallState::default()
        });
        self.request(
            rpc_request::Request::CallPlace(whatfast_protocol::CallPlaceRequest {
                chat_id: transport,
                video,
            }),
            PendingRequest::CallPlace,
        );
    }

    pub(crate) fn call_accept(&mut self) {
        let Some(call) = self.store.call.as_mut() else {
            return;
        };
        // Answering with video needs the offer to carry it and the codec of
        // this machine to be there.
        let video = call.video && crate::call_video::ffmpeg().is_some();
        call.video = video;
        let call_id = call.call_id.clone();
        // The bar changes now, not when the next update of the backend lands.
        call.phase = "connecting".into();
        self.request(
            rpc_request::Request::CallAccept(whatfast_protocol::CallAcceptRequest {
                call_id,
                video,
            }),
            PendingRequest::CallAccept,
        );
    }

    pub(crate) fn call_reject(&mut self) {
        let Some(call) = self.store.call.take() else {
            return;
        };
        self.stop_call_video();
        self.request(
            rpc_request::Request::CallReject(whatfast_protocol::CallRejectRequest {
                call_id: call.call_id,
            }),
            PendingRequest::CallReject,
        );
    }

    pub(crate) fn call_hangup(&mut self) {
        let Some(call) = self.store.call.clone() else {
            return;
        };
        // A call that has no id yet is still being placed: the answer of the
        // backend ends it, so no request goes with an empty id.
        if !call.call_id.is_empty() {
            self.request(
                rpc_request::Request::CallHangup(whatfast_protocol::CallHangupRequest {
                    call_id: call.call_id,
                }),
                PendingRequest::CallHangup,
            );
        }
        self.store.call = None;
        self.stop_call_audio();
        self.stop_call_video();
    }

    pub(crate) fn call_toggle_mute(&mut self) {
        let Some(call) = self.store.call.clone() else {
            return;
        };
        let muted = !call.muted;
        self.request(
            rpc_request::Request::CallMute(whatfast_protocol::CallMuteRequest {
                call_id: call.call_id.clone(),
                muted,
            }),
            PendingRequest::CallMute,
        );
        if let Some(live) = self.store.call.as_mut()
            && live.call_id == call.call_id
        {
            live.muted = muted;
        }
        if let Some(capture) = &self.call_capture {
            capture.set_muted(muted);
        }
    }

    /// Turns the camera of a video call off, or back on.
    ///
    /// Off drops the encoder and stops sending: the peer keeps the last
    /// picture, which is what a camera that is off looks like.
    pub(crate) fn call_toggle_camera(&mut self) {
        let Some(call) = self.store.call.as_ref() else {
            return;
        };
        if !call.video {
            return;
        }
        if self.call_video.camera_on {
            self.call_video.camera_on = false;
            self.call_camera = None; // dropping it kills ffmpeg
            self.local_decoder = None;
            self.call_video.local = None;
            return;
        }
        self.call_video.camera_on = true;
        match crate::call_video::Camera::open() {
            Ok(camera) => self.call_camera = Some(camera),
            Err(error) => {
                eprintln!("call video: {error}");
                self.call_video.error = Some(i18n::t("The camera could not open.").into());
            }
        }
    }

    /// Opens the microphone and the speaker for the live call, and starts
    /// the pump task that carries the microphone frames to the bridge.
    pub(crate) fn start_call_audio(
        &mut self,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.call_capture.is_some() {
            return; // already flowing
        }
        let capture = match crate::call_audio::Capture::open() {
            Ok(capture) => capture,
            Err(error) => {
                self.store.toast_error =
                    Some(i18n::t("The microphone could not open for the call.").into());
                eprintln!("call audio: {error}");
                return;
            }
        };
        // The mute of the last call does not follow the new one: the capture
        // starts at the state the bar shows.
        let muted = self.store.call.as_ref().is_some_and(|call| call.muted);
        capture.set_muted(muted);
        let playback = match crate::call_audio::Playback::open() {
            Ok(playback) => Arc::new(playback),
            Err(error) => {
                self.store.toast_error =
                    Some(i18n::t("The speaker could not open for the call.").into());
                eprintln!("call audio: {error}");
                return;
            }
        };
        self.call_playback = Some(Arc::clone(&playback));
        // A clone of the receiver wakes this task the moment a frame is
        // ready. Dropping the capture closes the channel, so stopping the
        // call ends the loop without waiting for any timer.
        let frames = capture.receiver();
        self.call_capture = Some(capture);
        self.call_audio_id = Some(call_id.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let first = match frames.recv().await {
                    Ok(frame) => frame,
                    Err(_) => return, // the capture was dropped
                };
                let Ok(live) = this.update(cx, |app, _| {
                    let Some(call_id) = app.call_audio_id.clone() else {
                        return false;
                    };
                    // The frame that woke us plus all the ones already in the
                    // queue are drained into an owned list first, so the
                    // mutable borrow of the app ends before the sends.
                    let mut batch: Vec<Vec<u8>> = Vec::new();
                    let mut ready = vec![first];
                    while let Ok(frame) = frames.try_recv() {
                        ready.push(frame);
                    }
                    for frame in ready {
                        let mut pcm = Vec::with_capacity(frame.len() * 2);
                        for sample in frame {
                            pcm.extend_from_slice(&sample.to_le_bytes());
                        }
                        batch.push(pcm);
                    }
                    for pcm in batch {
                        app.request(
                            rpc_request::Request::CallAudio(whatfast_protocol::CallAudioRequest {
                                call_id: call_id.clone(),
                                pcm,
                            }),
                            PendingRequest::CallAudio,
                        );
                    }
                    app.call_capture.is_some()
                }) else {
                    return; // the window closed
                };
                if !live {
                    return;
                }
            }
        })
        .detach();
    }

    pub(crate) fn stop_call_audio(&mut self) {
        self.call_audio_id = None;
        if let Some(capture) = &self.call_capture {
            // The mute is a static flag that outlives the capture: it does
            // not follow the next call.
            capture.set_muted(false);
        }
        self.call_capture = None; // dropping closes the microphone and ends the pump
        if let Some(playback) = &self.call_playback {
            playback.flush();
        }
        self.call_playback = None;
    }

    /// Opens the camera and the two decoders of a video call.
    ///
    /// The local preview decodes the very stream that leaves toward the
    /// bridge: one encode, one extra decode, and no second open of the camera.
    pub(crate) fn start_call_video(
        &mut self,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wants_video = self.store.call.as_ref().is_some_and(|call| call.video);
        if !wants_video || self.call_video_id.as_deref() == Some(call_id) {
            return;
        }
        self.call_video_id = Some(call_id.to_owned());
        self.call_video.on = true;
        self.call_video.error = None;
        if crate::call_video::ffmpeg().is_none() {
            self.call_video.on = false;
            self.call_video.error =
                Some(i18n::t("Video calls need ffmpeg, which is not installed.").into());
            if let Some(call) = self.store.call.as_mut() {
                call.video = false;
            }
            return;
        }
        match crate::call_video::Camera::open() {
            Ok(camera) => {
                match crate::call_video::Decoder::open() {
                    Ok(decoder) => self.local_decoder = Some(decoder),
                    Err(error) => eprintln!("call video: {error}"),
                }
                self.call_camera = Some(camera);
                self.call_video.camera_on = true;
            }
            Err(error) => {
                eprintln!("call video: {error}");
                self.call_video.camera_on = false;
                self.call_video.error = Some(i18n::t("The camera could not open.").into());
            }
        }
        self.start_call_video_pump(window, cx);
    }

    /// The clock of the video: the camera out, the pictures in.
    pub(crate) fn start_call_video_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.call_video_generation = self.call_video_generation.wrapping_add(1);
        let generation = self.call_video_generation;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                Timer::after(std::time::Duration::from_millis(20)).await;
                let Ok(live) = this.update(cx, |app, cx| {
                    if app.call_video_generation != generation {
                        return false;
                    }
                    app.pump_call_video(cx);
                    app.call_video_id.is_some()
                }) else {
                    return; // the window closed
                };
                if !live {
                    return;
                }
            }
        })
        .detach();
    }

    /// One step of the video pump: the camera toward the bridge and the
    /// decoded pictures toward the overlay.
    pub(crate) fn pump_call_video(&mut self, cx: &mut Context<Self>) {
        let Some(call_id) = self.call_video_id.clone() else {
            return;
        };
        if let Some(camera) = self.call_camera.take() {
            let mut batch: Vec<Vec<u8>> = Vec::new();
            while let Some(chunk) = camera.try_take() {
                batch.push(chunk);
            }
            let failed = camera.failed();
            let ended = camera.ended();
            if failed {
                self.call_video.camera_on = false;
                self.call_video.error = Some(i18n::t("The camera could not open.").into());
            } else if ended {
                self.call_video.camera_on = false;
                self.call_video.error = Some(i18n::t("The camera stopped.").into());
            } else {
                self.call_camera = Some(camera);
            }
            for chunk in batch {
                if let Some(local) = &self.local_decoder {
                    local.push(chunk.clone());
                }
                self.request(
                    rpc_request::Request::CallVideo(whatfast_protocol::CallVideoRequest {
                        call_id: call_id.clone(),
                        data: chunk,
                    }),
                    PendingRequest::CallVideo,
                );
            }
        }
        let mut painted = false;
        // A decoder that died gets a new process: the encoder repeats its
        // headers, so the next keyframe resynchronizes it.
        if self.local_decoder.is_none() && self.call_camera.is_some() {
            match crate::call_video::Decoder::open() {
                Ok(decoder) => self.local_decoder = Some(decoder),
                Err(error) => eprintln!("call video: {error}"),
            }
        }
        if let Some(decoder) = self.local_decoder.as_mut() {
            let alive = decoder.alive();
            while let Some(decoded) = decoder.try_take() {
                if let Some(image) = call_image(decoded) {
                    self.call_video.local = Some(image);
                    painted = true;
                }
            }
            if !alive {
                self.local_decoder = None;
            }
        }
        if let Some(decoder) = self.call_decoder.as_mut() {
            let alive = decoder.alive();
            while let Some(decoded) = decoder.try_take() {
                if let Some(image) = call_image(decoded) {
                    self.call_video.remote = Some(image);
                    painted = true;
                }
            }
            if !alive {
                self.call_decoder = None;
            }
        }
        if painted {
            cx.notify();
        }
    }

    pub(crate) fn stop_call_video(&mut self) {
        self.call_video_id = None;
        // The pump of this call stops at its next step.
        self.call_video_generation = self.call_video_generation.wrapping_add(1);
        self.call_camera = None;
        self.call_decoder = None;
        self.local_decoder = None;
        self.call_video.reset();
    }
}
