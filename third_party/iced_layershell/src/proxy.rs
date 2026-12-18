use futures::{
    Sink,
    channel::mpsc,
    task::{Context, Poll},
};
use iced_graphics::shell;
use iced_runtime::{Action, window};
use layershellev::calloop::channel::Sender as WlSender;
use std::pin::Pin;

/// Wakes an event loop that does not wait on the channel itself (iwannaread
/// patch 0006: the Win32 backend waits for window messages).
type Waker = std::sync::Arc<dyn Fn() + Send + Sync>;

/// An event loop proxy that implements `Sink`.
/// NOTE: not proxy anything now
pub struct IcedProxy<Message: 'static>(WlSender<Message>, Option<Waker>);

impl<Message: 'static> std::fmt::Debug for IcedProxy<Message> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("IcedProxy").finish_non_exhaustive()
    }
}

impl<Message: 'static> Clone for IcedProxy<Message> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl<T: 'static> IcedProxy<T> {
    pub fn new(sender: WlSender<T>) -> Self {
        Self(sender, None)
    }
    /// A proxy that also calls `wake` after each send (iwannaread patch 0006).
    #[allow(unused)]
    pub fn with_waker(sender: WlSender<T>, wake: Waker) -> Self {
        Self(sender, Some(wake))
    }
    #[allow(unused)]
    pub fn send_action(&self, action: T) {
        self.0.send(action).ok();
        self.wake();
    }
    fn wake(&self) {
        if let Some(wake) = &self.1 {
            wake();
        }
    }
}

impl<Message: 'static> Sink<Action<Message>> for IcedProxy<Action<Message>> {
    type Error = mpsc::SendError;

    fn poll_ready(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, message: Action<Message>) -> Result<(), Self::Error> {
        self.0.send(message).ok();
        self.wake();
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
}

impl<T> shell::Notifier for IcedProxy<Action<T>>
where
    T: Send,
{
    fn request_redraw(&self) {
        self.send_action(Action::Window(window::Action::RedrawAll));
    }

    fn invalidate_layout(&self) {
        self.send_action(Action::Window(window::Action::RelayoutAll));
    }

    fn tick(&self) {
        self.send_action(Action::Tick);
    }
}
