//! What `update` asks for besides changing the state: work whose answer comes back as a
//! message, and things only the window can do.

use std::future::Future;
use std::pin::Pin;

/// Something only the window can do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    /// Puts the keyboard focus in the field with this name.
    Focus(&'static str),
    /// Scrolls the list with this name to this many pixels from its top.
    ScrollTo(&'static str, f32),
    Minimize,
    ToggleMaximize,
    Raise,
    Close,
    Quit,
}

pub struct Task<M> {
    pub jobs: Vec<Pin<Box<dyn Future<Output = M> + Send>>>,
    pub effects: Vec<Effect>,
}

impl<M: Send + 'static> Task<M> {
    pub fn none() -> Self {
        Task {
            jobs: Vec::new(),
            effects: Vec::new(),
        }
    }

    /// Runs `future`; its answer comes back to `update` as the message `map` makes of it.
    pub fn perform<T>(
        future: impl Future<Output = T> + Send + 'static,
        map: impl FnOnce(T) -> M + Send + 'static,
    ) -> Self {
        Task {
            jobs: vec![Box::pin(async move { map(future.await) })],
            effects: Vec::new(),
        }
    }

    pub fn done(message: M) -> Self {
        Self::perform(async {}, |()| message)
    }

    pub fn effect(effect: Effect) -> Self {
        Task {
            jobs: Vec::new(),
            effects: vec![effect],
        }
    }

    pub fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
        let mut all = Self::none();
        for task in tasks {
            all.jobs.extend(task.jobs);
            all.effects.extend(task.effects);
        }
        all
    }
}
