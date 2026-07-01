use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// A cached response entry, storing both the body and content type.
#[derive(Clone)]
pub struct CacheEntry {
    pub body: Arc<Vec<u8>>,
    pub content_type: String,
}

/// RAM-only cache based on a thread-safe HashMap.
/// Designed for fast, concurrent access to cached web assets (HTML, images, JS).
pub struct RamCache {
    /// The inner store, protected by an RwLock to allow multiple concurrent readers
    /// or a single writer. We wrap values in Arc to avoid expensive cloning of large payloads.
    store: RwLock<HashMap<String, CacheEntry>>,
}

impl RamCache {
    /// Creates a new, empty RamCache.
    pub fn new() -> Self {
        Self {
            store: RwLock::new(HashMap::new()),
        }
    }

    /// Retrieves a cached entry by its key (e.g., URL).
    pub fn get(&self, key: &str) -> Option<CacheEntry> {
        let lock = self.store.read().expect("RwLock poisoned");
        lock.get(key).cloned()
    }

    /// Inserts a new asset into the cache with its content type.
    pub fn set(&self, key: String, value: Vec<u8>, content_type: String) {
        let mut lock = self.store.write().expect("RwLock poisoned");
        lock.insert(
            key,
            CacheEntry {
                body: Arc::new(value),
                content_type,
            },
        );
    }

    /// Clears the entire RAM cache.
    pub fn clear(&self) {
        let mut lock = self.store.write().expect("RwLock poisoned");
        lock.clear();
    }
}
