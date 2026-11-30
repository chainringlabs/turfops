//! Running a piece of work so that a panic inside it is caught where it happened
//! (DEPLOY-GUARD-002, SYNC-SCHED-024). Relies on the build unwinding on panic.

use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::task::{Context, Poll};

struct Caught<F>(Pin<Box<F>>);

impl<F: Future> Future for Caught<F> {
    type Output = Result<F::Output, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let inner = self.0.as_mut();
        match catch_unwind(AssertUnwindSafe(|| inner.poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
            Err(payload) => Poll::Ready(Err(message_of(payload.as_ref()))),
        }
    }
}

fn message_of(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic that carried no message".to_string()
    }
}

/// `work`'s value, or the message of the panic that ended it.
// @spec DEPLOY-GUARD-002, SYNC-SCHED-024
pub async fn caught<T>(work: impl Future<Output = T>) -> Result<T, String> {
    Caught(Box::pin(work)).await
}
