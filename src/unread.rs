// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use tokio::sync::watch;
use uuid::Uuid;

static COUNTS: LazyLock<Mutex<HashMap<Uuid, usize>>> = LazyLock::new(Mutex::default);
static TOTAL: LazyLock<watch::Sender<usize>> = LazyLock::new(|| watch::channel(0).0);

fn publish(counts: &HashMap<Uuid, usize>) {
    TOTAL.send_replace(counts.values().sum());
}

pub fn record(account: Uuid, count: usize) {
    let mut counts = COUNTS.lock().unwrap_or_else(|error| error.into_inner());
    counts.insert(account, count);
    publish(&counts);
}

pub fn retain(accounts: &[Uuid]) {
    let mut counts = COUNTS.lock().unwrap_or_else(|error| error.into_inner());
    counts.retain(|account, _| accounts.contains(account));
    publish(&counts);
}

pub fn subscribe() -> watch::Receiver<usize> {
    TOTAL.subscribe()
}
