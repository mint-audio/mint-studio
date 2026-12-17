//! Shares the client's `state.subscribe` budget between device instances.

use std::collections::{BTreeSet, HashMap};

use crate::sink::{StateChange, StateSource};
use crate::value::ControlValue;

pub type InstanceKey = u64;

/// What one connected mapping instance wants to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wants {
    pub key: InstanceKey,
    /// `mapping.<mapping id>.<device index>` (the engine allows no colon in an id), used as the subscription id while the instance has its own.
    pub id: String,
    pub paths: BTreeSet<String>,
    pub rate_hz: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Group {
    id: String,
    paths: BTreeSet<String>,
    rate_hz: u32,
    members: Vec<Wants>,
}

pub struct Multiplexer {
    max_subscriptions: usize,
    groups: Vec<Group>,
}

impl Multiplexer {
    /// `max_subscriptions` is what this client may use of the engine's 16, leaving room for others.
    pub fn new(max_subscriptions: usize) -> Self {
        Self { max_subscriptions: max_subscriptions.clamp(1, 16), groups: Vec::new() }
    }

    pub fn subscription_ids(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(|g| g.id.as_str())
    }

    /// Re-plans for the full set of connected instances and applies the difference to `source`.
    /// A group whose members or paths changed is subscribed again so everyone gets a fresh snapshot.
    pub fn plan(&mut self, mut wants: Vec<Wants>, source: &mut dyn StateSource) {
        wants.sort_by_key(|w| w.key);
        wants.retain(|w| !w.paths.is_empty());
        let groups: Vec<Group> = if wants.len() <= self.max_subscriptions {
            wants.into_iter().map(|w| Group { id: w.id.clone(), paths: w.paths.clone(), rate_hz: w.rate_hz, members: vec![w] }).collect()
        } else {
            let mut shared: Vec<Group> = (0..self.max_subscriptions)
                .map(|g| Group { id: format!("mapping-shared.{g}"), paths: BTreeSet::new(), rate_hz: 1, members: Vec::new() })
                .collect();
            for (i, w) in wants.into_iter().enumerate() {
                let group = &mut shared[i % self.max_subscriptions];
                group.paths.extend(w.paths.iter().cloned());
                group.rate_hz = group.rate_hz.max(w.rate_hz);
                group.members.push(w);
            }
            shared
        };
        for old in &self.groups {
            if !groups.iter().any(|g| g.id == old.id) {
                source.unsubscribe(&old.id);
            }
        }
        for group in &groups {
            if self.groups.iter().find(|o| o.id == group.id) != Some(group) {
                source.subscribe(&group.id, &group.paths.iter().cloned().collect::<Vec<_>>(), group.rate_hz.clamp(1, 120));
            }
        }
        self.groups = groups;
    }

    /// Splits one `control.changed` into the changes each member listed.
    pub fn route(&self, change: &StateChange) -> Vec<(InstanceKey, Vec<(String, ControlValue)>)> {
        let Some(group) = self.groups.iter().find(|g| g.id == change.subscription) else { return Vec::new() };
        let mut by_member: HashMap<InstanceKey, Vec<(String, ControlValue)>> = HashMap::new();
        for (path, value) in &change.changes {
            for member in group.members.iter().filter(|m| m.paths.contains(path)) {
                by_member.entry(member.key).or_default().push((path.clone(), value.clone()));
            }
        }
        let mut routed: Vec<_> = by_member.into_iter().collect();
        routed.sort_by_key(|(k, _)| *k);
        routed
    }
}
