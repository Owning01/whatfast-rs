//! The visible state of the video of a call.
//!
//! The camera and the decoder live in `whatfast-media`, without GPUI. What
//! the window paints is here: the two pictures already decoded to
//! `RenderImage` and the message of the error, when there is one.

/// The visible state of the video of a call.
#[derive(Default)]
pub(crate) struct CallVideo {
    /// True when this call carries video: the overlay shows the panel.
    pub(crate) on: bool,
    /// True while the camera is sending: the bar offers to turn it off.
    pub(crate) camera_on: bool,
    /// The last picture of the peer.
    pub(crate) remote: Option<std::sync::Arc<gpui::RenderImage>>,
    /// The last picture of the camera, shown small over the remote one.
    pub(crate) local: Option<std::sync::Arc<gpui::RenderImage>>,
    /// Why the video is not there, when it is not.
    pub(crate) error: Option<gpui::SharedString>,
}

impl CallVideo {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}
