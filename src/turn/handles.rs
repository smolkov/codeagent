//! Handles a session keeps to change a running turn: the model, the active
//! skills, and why a turn is cancelled.

use std::sync::{Arc, Mutex};

use crate::config::Model;
use crate::provider::Provider;
use crate::sync::lock;

/// The provider and model of a session, with its `provider/model` name. The
/// session can change them while a turn runs; the change applies from the
/// next request.
#[derive(Clone)]
pub struct ModelHandle(Arc<Mutex<Current>>);

#[derive(Clone)]
struct Current {
    provider: Arc<dyn Provider>,
    model: Model,
    /// `provider/model`; empty when not known.
    name: String,
}

impl ModelHandle {
    pub fn new(provider: Arc<dyn Provider>, model: Model, name: String) -> ModelHandle {
        ModelHandle(Arc::new(Mutex::new(Current {
            provider,
            model,
            name,
        })))
    }

    pub fn get(&self) -> (Arc<dyn Provider>, Model) {
        let current = lock(&self.0);
        (current.provider.clone(), current.model.clone())
    }

    /// The provider, the model and its `provider/model` name, read at once.
    pub(super) fn get_named(&self) -> (Arc<dyn Provider>, Model, String) {
        let current = lock(&self.0).clone();
        (current.provider, current.model, current.name)
    }

    pub fn set(&self, provider: Arc<dyn Provider>, model: Model, name: String) {
        *lock(&self.0) = Current {
            provider,
            model,
            name,
        };
    }
}

/// The active skills of a session (RFC 0023). The session changes them
/// while a turn may run; the runner takes the change before its next model
/// request.
#[derive(Clone, Default)]
pub struct SkillsHandle(Arc<Mutex<(u64, Vec<crate::skills::Active>)>>);

impl SkillsHandle {
    pub fn set(&self, skills: Vec<crate::skills::Active>) {
        let mut current = lock(&self.0);
        current.0 += 1;
        current.1 = skills;
    }

    pub fn get(&self) -> Vec<crate::skills::Active> {
        lock(&self.0).1.clone()
    }

    /// The skills, if they changed after version `seen`, with the new
    /// version.
    pub(super) fn changed_since(&self, seen: u64) -> Option<(u64, Vec<crate::skills::Active>)> {
        let current = lock(&self.0);
        (current.0 != seen).then(|| (current.0, current.1.clone()))
    }
}

/// The agent of a session (RFC 0036). The session changes it while a turn
/// may run; the runner takes the change when the next turn starts. `None`:
/// `build`, as a session without an agent.
#[derive(Clone, Default)]
pub struct AgentHandle(Arc<Mutex<(u64, Option<Arc<crate::agents::Applied>>)>>);

impl AgentHandle {
    pub fn set(&self, agent: Option<crate::agents::Applied>) {
        let mut current = lock(&self.0);
        current.0 += 1;
        current.1 = agent.map(Arc::new);
    }

    pub fn get(&self) -> Option<Arc<crate::agents::Applied>> {
        lock(&self.0).1.clone()
    }

    /// The agent, if it changed after version `seen`, with the new version.
    pub(super) fn changed_since(
        &self,
        seen: u64,
    ) -> Option<(u64, Option<Arc<crate::agents::Applied>>)> {
        let current = lock(&self.0);
        (current.0 != seen).then(|| (current.0, current.1.clone()))
    }
}

/// Why the session cancels a turn, if not because of the user: the calls
/// not run and the notice say so. Read once when the turn ends.
#[derive(Clone, Default)]
pub struct CancelReason(Arc<Mutex<Option<String>>>);

impl CancelReason {
    pub fn set(&self, why: impl Into<String>) {
        *lock(&self.0) = Some(why.into());
    }

    pub(super) fn get(&self) -> Option<String> {
        lock(&self.0).clone()
    }

    pub(super) fn take(&self) -> Option<String> {
        lock(&self.0).take()
    }
}
