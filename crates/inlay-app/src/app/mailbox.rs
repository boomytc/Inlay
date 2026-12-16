//! UI 的结果通道。在真正派发工作时才创建，空轮询不分配，也不会唤醒后台执行器。
use std::cell::OnceCell;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

#[cfg(test)]
thread_local! {
    static CREATED:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
}
#[cfg(test)]
pub(super) fn created() -> usize {
    CREATED.get()
}

type Endpoints<T> = (Sender<T>, Receiver<T>);
pub(crate) struct Mailbox<T>(OnceCell<Box<Endpoints<T>>>);
impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self(OnceCell::new())
    }
}
impl<T> std::fmt::Debug for Mailbox<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailbox")
            .field("opened", &self.0.get().is_some())
            .finish()
    }
}
impl<T> Mailbox<T> {
    pub(crate) fn sender(&self) -> Sender<T> {
        self.0
            .get_or_init(|| {
                #[cfg(test)]
                CREATED.set(CREATED.get() + 1);
                Box::new(mpsc::channel())
            })
            .0
            .clone()
    }
    pub(crate) fn try_recv(&self) -> Result<T, TryRecvError> {
        self.0.get().ok_or(TryRecvError::Empty)?.1.try_recv()
    }
    #[cfg(test)]
    pub(crate) fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<T, mpsc::RecvTimeoutError> {
        self.0
            .get()
            .ok_or(mpsc::RecvTimeoutError::Disconnected)?
            .1
            .recv_timeout(timeout)
    }
    #[cfg(test)]
    pub(crate) fn opened(&self) -> bool {
        self.0.get().is_some()
    }
}
#[test]
fn a_dormant_mailbox_never_allocates_a_queue_and_reset_disconnects_old_senders() {
    assert_eq!(
        std::mem::size_of::<Mailbox<Vec<u8>>>(),
        std::mem::size_of::<usize>()
    );
    let mut inbox = Mailbox::default();
    for _ in 0..100 {
        assert_eq!(inbox.try_recv(), Err(TryRecvError::Empty));
    }
    assert!(!inbox.opened());
    let tx = inbox.sender();
    tx.send(1).unwrap();
    assert_eq!(inbox.try_recv(), Ok(1));
    inbox = Mailbox::default();
    assert!(tx.send(2).is_err());
    assert!(!inbox.opened());
}
