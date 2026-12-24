"""El proyecto inventado de las capturas: una tienda que sigue vendiendo sin conexión.

Todo lo que se ve en las capturas sale de aquí. Va en inglés, como la app.
"""

QUEUE_OLD = '''use crate::edit::Edit;

/// Edits waiting to reach the server.
#[derive(Default)]
pub struct Queue {
    items: Vec<Edit>,
}

impl Queue {
    pub fn push(&mut self, edit: Edit) {
        self.items.push(edit);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}
'''

QUEUE_NEW = '''use crate::edit::Edit;
use std::{collections::VecDeque, fs, io, path::PathBuf};

/// Edits waiting to reach the server, kept on disk.
pub struct Queue {
    items: VecDeque<Edit>,
    path: PathBuf,
}

impl Queue {
    pub fn open(path: PathBuf) -> io::Result<Queue> {
        let items = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(_) => VecDeque::new(),
        };
        Ok(Queue { items, path })
    }

    pub fn push(&mut self, edit: Edit) -> io::Result<()> {
        self.items.push_back(edit);
        fs::write(&self.path, serde_json::to_vec(&self.items)?)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}
'''

REPLAY_OLD = '''use crate::{api, queue::Queue};

pub fn replay(queue: &mut Queue) {
    for edit in queue.drain() {
        api::send(&edit);
    }
}
'''

REPLAY_NEW = '''use crate::{api, queue::Queue};

/// Sends the oldest edit first and stops at the first one that fails.
pub fn replay(queue: &mut Queue) -> Result<usize, api::Error> {
    let mut sent = 0;
    while let Some(edit) = queue.front() {
        api::send(edit)?;
        queue.pop_front();
        sent += 1;
    }
    Ok(sent)
}
'''

OFFLINE_TEST = '''use tienda::{edit::Edit, queue::Queue};

#[test]
fn edits_survive_a_reload() {
    let path = std::env::temp_dir().join("tienda-queue.json");
    Queue::open(path.clone()).unwrap().push(Edit::price(7, 1250)).unwrap();
    assert_eq!(Queue::open(path).unwrap().len(), 1);
}
'''

BASE = {
    "Cargo.toml": '[package]\nname = "tienda"\nversion = "0.4.0"\nedition = "2024"\n\n[dependencies]\nserde_json = "1"\n',
    "README.md": "# tienda\n\nA point of sale for small shops.\n",
    ".gitignore": "/target\n",
    "src/main.rs": 'fn main() {\n    tienda::run();\n}\n',
    "src/lib.rs": "pub mod api;\npub mod checkout;\npub mod edit;\npub mod queue;\npub mod search;\npub mod sync;\n\npub fn run() {}\n",
    "src/api.rs": "use crate::edit::Edit;\n\npub struct Error;\n\npub fn send(_edit: &Edit) -> Result<(), Error> {\n    Ok(())\n}\n",
    "src/edit.rs": "pub struct Edit {\n    pub product: u32,\n    pub cents: u32,\n}\n",
    "src/checkout.rs": "pub fn total(cents: &[u32]) -> u32 {\n    cents.iter().sum()\n}\n",
    "src/search.rs": "pub fn search<'a>(names: &[&'a str], text: &str) -> Vec<&'a str> {\n    names.iter().copied().filter(|n| n.contains(text)).collect()\n}\n",
    "src/queue.rs": QUEUE_OLD,
    "src/sync/replay.rs": REPLAY_OLD,
    "src/sync/mod.rs": "pub mod replay;\n",
}

# (rama, autor, mensaje, archivos). El primero de cada rama sale de main.
COMMITS = [
    ("main", "Ana", "First sale", BASE),
    ("main", "Leo", "Receipts show the tax", {"src/checkout.rs": "pub fn total(cents: &[u32], tax: u32) -> u32 {\n    let sum: u32 = cents.iter().sum();\n    sum + sum * tax / 100\n}\n"}),
    ("feat/offline-queue", "Ana", "Keep the queue on disk", {"src/queue.rs": QUEUE_NEW}),
    ("feat/offline-queue", "Ana", "Replay edits in order", {"src/sync/replay.rs": REPLAY_NEW, "tests/offline.rs": OFFLINE_TEST}),
    ("docs/offline", "Leo", "Explain how selling offline works", {"README.md": "# tienda\n\nA point of sale for small shops.\n\n## Without connection\n\nKeep selling. Edits are sent when it returns.\n"}),
    ("fix/safari-checkout", "Ana", "Checkout works on Safari", {"src/api.rs": "use crate::edit::Edit;\n\n#[derive(Debug)]\npub struct Error;\n\npub fn send(_edit: &Edit) -> Result<(), Error> {\n    Ok(())\n}\n"}),
]

PRS = [
    {"number": 214, "title": "Queue edits while offline", "author": {"login": "ana"}, "headRefName": "feat/offline-queue", "baseRefName": "main",
     "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": "APPROVED",
     "url": "https://github.com/example/tienda/pull/214", "isDraft": False,
     "body": "Edits made without connection were **lost when the page reloaded**.\n\n"
             "- Every edit is written to disk before it is sent.\n- When the connection returns, the oldest goes first."},
    {"number": 212, "title": "Explain how selling offline works", "author": {"login": "leo"}, "headRefName": "docs/offline", "baseRefName": "main",
     "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "url": "https://github.com/example/tienda/pull/212", "body": ""},
    {"number": 209, "title": "Checkout works on Safari", "author": {"login": "ana"}, "headRefName": "fix/safari-checkout", "baseRefName": "main",
     "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": "APPROVED",
     "url": "https://github.com/example/tienda/pull/209", "body": ""},
]

PLAN = ["Keep it on disk", "Replay in order", "Test the reload", "Update the guide"]
