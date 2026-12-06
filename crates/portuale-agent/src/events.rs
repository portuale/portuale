//! Job-state and event-line events for the connections that subscribed.
//!
//! A subscriber learns that a job changed state without polling. The runner's
//! threads publish with a non-blocking send, so a client that stops reading
//! never stalls the queue: its full queue cuts the subscription off and the
//! receiver reports one [`JobEvent::Lagged`] after the events still buffered.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use portuale_agent_proto::{JobEvent, JobId};
use tokio::sync::mpsc::{self, Receiver, Sender, error::TrySendError};

/// The most events one subscription may queue before it is cut off.
pub const SUBSCRIPTION_CAPACITY: usize = 64;

/// One connection's subscription to job-state events.
pub struct Subscription {
    events: Receiver<JobEvent>,
    /// Set by the publisher when it cut the subscription off. Read once, after
    /// the queue is drained, so the client learns why the stream ended.
    lagged: Arc<AtomicBool>,
}

impl Subscription {
    /// The next event, [`JobEvent::Lagged`] once at the end of a stream cut
    /// short, or `None` when the stream is over.
    pub async fn recv(&mut self) -> Option<JobEvent> {
        match self.events.recv().await {
            Some(event) => Some(event),
            None => self.finish(),
        }
    }

    /// A blocking [`Self::recv`], for tests and other threads with no runtime.
    pub fn blocking_recv(&mut self) -> Option<JobEvent> {
        match self.events.blocking_recv() {
            Some(event) => Some(event),
            None => self.finish(),
        }
    }

    /// Report a cut stream once.
    fn finish(&mut self) -> Option<JobEvent> {
        if self.lagged.swap(false, Ordering::SeqCst) {
            Some(JobEvent::Lagged)
        } else {
            None
        }
    }
}

/// Every live subscription, offered each event by the runner.
#[derive(Default)]
pub struct Publishers {
    inner: Mutex<Vec<Publisher>>,
}

/// One subscription as the publishing side sees it.
struct Publisher {
    /// The job this subscription asked for, or `None` for every job.
    job: Option<JobId>,
    sender: Sender<JobEvent>,
    lagged: Arc<AtomicBool>,
}

impl Publishers {
    /// Add a subscription for `job`'s events, or for every job when `None`.
    ///
    /// The filter is kept here, so an event for another job never enters the
    /// subscription's queue.
    pub fn subscribe(&self, job: Option<JobId>) -> Subscription {
        let (sender, events) = mpsc::channel(SUBSCRIPTION_CAPACITY);
        let lagged = Arc::new(AtomicBool::new(false));
        lock(&self.inner).push(Publisher {
            job,
            sender,
            lagged: Arc::clone(&lagged),
        });
        Subscription { events, lagged }
    }

    /// Offer `event` to every subscription whose filter accepts it.
    ///
    /// The send never blocks. A subscription whose queue is full is dropped and
    /// marked lagged; one whose receiver is gone is dropped too.
    pub fn publish(&self, event: &JobEvent) {
        let (JobEvent::State { job, .. } | JobEvent::Raw { job, .. }) = event else {
            return;
        };
        let mut publishers = lock(&self.inner);
        publishers.retain(|publisher| match &publisher.job {
            Some(wanted) if wanted != job => true,
            _ => match publisher.sender.try_send(event.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    publisher.lagged.store(true, Ordering::SeqCst);
                    false
                }
                Err(TrySendError::Closed(_)) => false,
            },
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}
