use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{debug, trace};

use super::types::*;

/// Deduplicates and normalizes events before passing to state and signal layers.
pub struct EventNormalizer {
    seen: Arc<RwLock<HashSet<EventKey>>>,
    max_seen_size: usize,
}

impl EventNormalizer {
    pub fn new(max_seen_size: usize) -> Self {
        Self {
            seen: Arc::new(RwLock::new(HashSet::new())),
            max_seen_size,
        }
    }

    /// Process an event, returning it only if not a duplicate.
    pub async fn normalize(&self, event: PumpEvent) -> Option<PumpEvent> {
        let key = self.event_key(&event);

        let mut seen = self.seen.write().await;
        if seen.contains(&key) {
            trace!(slot = key.slot, "Duplicate event filtered");
            return None;
        }

        seen.insert(key);

        // Evict oldest entries if we're over capacity
        if seen.len() > self.max_seen_size {
            // Simple eviction: clear half the set
            // In production, use a bounded LRU or ring buffer
            let to_remove: Vec<EventKey> = seen.iter().take(self.max_seen_size / 2).cloned().collect();
            for k in to_remove {
                seen.remove(&k);
            }
            debug!(
                new_size = seen.len(),
                "Evicted stale event keys"
            );
        }

        Some(event)
    }

    fn event_key(&self, event: &PumpEvent) -> EventKey {
        match event {
            PumpEvent::TokenCreated(e) => EventKey {
                slot: e.slot,
                signature: e.signature,
                instruction_index: 0,
            },
            PumpEvent::BondingCurveTrade(e) | PumpEvent::PumpSwapTrade(e) => EventKey {
                slot: e.slot,
                signature: e.signature,
                instruction_index: 0,
            },
            PumpEvent::MigrationStarted(e) => EventKey {
                slot: e.slot,
                signature: e.signature,
                instruction_index: 0,
            },
            PumpEvent::PoolCreated(e) => EventKey {
                slot: e.slot,
                signature: e.signature,
                instruction_index: 0,
            },
        }
    }
}
