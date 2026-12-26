use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

/// Typed event channel decoupling async SSH/SFTP/AI streams from any UI framework.
#[derive(Debug)]
pub struct EventSink<T> {
    tx: UnboundedSender<T>,
}

impl<T> Clone for EventSink<T> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl<T> EventSink<T> {
    pub fn channel() -> (Self, UnboundedReceiver<T>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn send(&self, event: T) -> Result<(), T> {
        self.tx.send(event).map_err(|err| err.0)
    }

    pub fn noop() -> Self {
        let (tx, _rx) = mpsc::unbounded_channel();
        Self { tx }
    }
}
