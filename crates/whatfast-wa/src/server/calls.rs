//! Las llamadas: colocar, aceptar, colgar, el audio y el video.

use super::*;

impl Server {
    pub(crate) async fn call_place(
        &mut self,
        request: whatfast_protocol::CallPlaceRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        let call_id =
            calls_call_helper_place(&session, &self.events, &request.chat_id, request.video)
                .await?;
        Ok(Handled {
            result: rpc_response::Result::CallPlace(whatfast_protocol::CallPlaceResponse {
                call_id,
            }),
            exit_after: false,
        })
    }

    pub(crate) async fn call_accept(
        &mut self,
        request: whatfast_protocol::CallAcceptRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        calls_call_helper_accept(&session, &self.events, &request.call_id, request.video).await?;
        Ok(Handled {
            result: rpc_response::Result::CallAccept(whatfast_protocol::CallAcceptResponse {}),
            exit_after: false,
        })
    }

    pub(crate) async fn call_reject(
        &mut self,
        request: whatfast_protocol::CallRejectRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        calls_call_helper_reject(&session, &request.call_id).await?;
        Ok(Handled {
            result: rpc_response::Result::CallReject(whatfast_protocol::CallRejectResponse {}),
            exit_after: false,
        })
    }

    pub(crate) async fn call_hangup(
        &mut self,
        request: whatfast_protocol::CallHangupRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        session
            .calls
            .hangup(&request.call_id)
            .await
            .map_err(|(code, message, retryable)| Failure {
                code,
                message,
                retryable,
            })?;
        Ok(Handled {
            result: rpc_response::Result::CallHangup(whatfast_protocol::CallHangupResponse {}),
            exit_after: false,
        })
    }

    pub(crate) async fn call_mute(
        &mut self,
        request: whatfast_protocol::CallMuteRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        session
            .calls
            .mute(&request.call_id, request.muted)
            .map_err(|(code, message, retryable)| Failure {
                code,
                message,
                retryable,
            })?;
        Ok(Handled {
            result: rpc_response::Result::CallMute(whatfast_protocol::CallMuteResponse {}),
            exit_after: false,
        })
    }

    pub(crate) async fn call_audio(
        &mut self,
        request: whatfast_protocol::CallAudioRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        let pcm = crate::calls::from_le_bytes(&request.pcm);
        session
            .calls
            .audio_in(&request.call_id, pcm)
            .map_err(|(code, message, retryable)| Failure {
                code,
                message,
                retryable,
            })?;
        Ok(Handled {
            result: rpc_response::Result::CallAudio(whatfast_protocol::CallAudioResponse {}),
            exit_after: false,
        })
    }

    pub(crate) async fn call_video(
        &mut self,
        request: whatfast_protocol::CallVideoRequest,
    ) -> Result<Handled, Failure> {
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        session
            .calls
            .video_in(&request.call_id, request.data)
            .map_err(|(code, message, retryable)| Failure {
                code,
                message,
                retryable,
            })?;
        Ok(Handled {
            result: rpc_response::Result::CallVideo(whatfast_protocol::CallVideoResponse {}),
            exit_after: false,
        })
    }
}
