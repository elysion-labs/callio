//! Threads that move the sound of one stream.

use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use crate::AudioError;

/// Whether a stream should go on.
pub(crate) struct Run(Arc<AtomicBool>);

impl Run {
    pub(crate) fn goes_on(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }
}

/// Reports to the opening thread, once, that the stream runs.
pub(crate) struct Ready<T>(Cell<Option<mpsc::SyncSender<Result<T, AudioError>>>>);

impl<T> Ready<T> {
    pub(crate) fn send(&self, value: T) {
        self.answer(Ok(value));
    }

    /// Whether this was the first answer. The opening thread may still listen after it, but
    /// takes no other.
    fn answer(&self, answer: Result<T, AudioError>) -> bool {
        let sender = self.0.take();
        sender.is_some_and(|sender| sender.send(answer).is_ok())
    }
}

/// Ends its stream when it is dropped.
pub(crate) struct StreamThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl StreamThread {
    /// Runs `stream` on its own thread and waits until it is ready or fails. A failure
    /// after that sets `lost`.
    pub(crate) fn start<T: Send + 'static>(
        name: &str,
        lost: &Arc<AtomicBool>,
        stream: impl FnOnce(&Run, &Ready<T>) -> Result<(), AudioError> + Send + 'static,
    ) -> Result<(Self, T), AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let run = Run(Arc::clone(&stop));
        let lost = Arc::clone(lost);
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let ready = Ready(Cell::new(Some(sender)));
                if let Err(error) = stream(&run, &ready)
                    && !ready.answer(Err(error))
                {
                    lost.store(true, Ordering::Relaxed);
                }
            })
            .map_err(|error| AudioError(error.to_string()))?;
        let ready = receiver
            .recv()
            .unwrap_or_else(|_| Err(AudioError("the audio thread stopped".to_owned())))?;
        let thread = Self {
            stop,
            thread: Some(thread),
        };
        Ok((thread, ready))
    }
}

impl Drop for StreamThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broken() -> AudioError {
        AudioError("broken".to_owned())
    }

    #[test]
    fn a_stream_that_fails_at_once_after_it_ran_is_lost() {
        // Whether the opening thread still listens then is a matter of luck.
        for turn in 0..500 {
            let lost = Arc::new(AtomicBool::new(false));
            let started = StreamThread::start("test", &lost, |_, ready| {
                ready.send(7);
                Err(broken())
            });
            let (thread, value) = started.expect("it ran");
            assert_eq!(value, 7);
            drop(thread);
            assert!(lost.load(Ordering::Relaxed), "turn {turn}");
        }
    }

    #[test]
    fn a_stream_that_never_ran_answers_why() {
        let lost = Arc::new(AtomicBool::new(false));
        let started = StreamThread::start("test", &lost, |_, _: &Ready<()>| Err(broken()));
        assert_eq!(started.err(), Some(broken()));
        assert!(!lost.load(Ordering::Relaxed), "it was never there");
        let started = StreamThread::start("test", &lost, |_, _: &Ready<()>| Ok(()));
        assert!(started.is_err());
    }
}
