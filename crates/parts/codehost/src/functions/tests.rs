use super::*;
use std::cell::Cell;

#[derive(Default)]
struct Reader {
    trees: Cell<usize>,
    batches: Cell<usize>,
    bad: Cell<bool>,
}

const SOURCE: &str = "fn night() { bell::ring(); }\n";

impl Objects for Reader {
    fn listing(&self, _: &str) -> Result<Vec<u8>, String> {
        self.trees.set(self.trees.get() + 1);
        Ok(format!(
            "120000 blob aaaa 7\tfake.rs\0\
             160000 commit bbbb -\tother.js\0\
             100644 blob cccc 1\troll.txt\0\
             100755 blob dddd {}\tsrc/watch.rs\0",
            SOURCE.len()
        )
        .into_bytes())
    }

    fn read_batch(&self, ids: Vec<u8>, limit: usize) -> Result<Vec<u8>, String> {
        assert_eq!(ids, b"dddd\n");
        self.batches.set(self.batches.get() + 1);
        if self.bad.replace(false) {
            return Ok(b"dddd missing\n".to_vec());
        }
        let reply = format!("dddd blob {}\n{SOURCE}\n", SOURCE.len()).into_bytes();
        assert!(reply.len() <= limit);
        Ok(reply)
    }
}

#[test]
fn function_indexes_build_once_and_evict_oldest() {
    let reader = Reader::default();
    let cache = Mutex::new(Cache {
        count: 2,
        ..Cache::default()
    });
    let get = |dir: &str, id: &str| {
        cached(&cache, Path::new(dir), id, |limit| {
            assert!(cache.try_lock().is_ok());
            index(&reader, id, limit)
        })
    };
    let counts = || (reader.trees.get(), reader.batches.get());
    assert_eq!(counts(), (0, 0));
    let first = get("watch", "aa11").unwrap();
    assert_eq!(first.files.len(), 1);
    let f = &first.files[0].functions[0];
    assert_eq!(&*f.name, "night");
    assert_eq!(&*f.calls[0].name, "ring");
    assert!(Arc::ptr_eq(&first, &get("watch", "aa11").unwrap()));
    assert_eq!(counts(), (1, 1));

    let second = get("watch", "bb22").unwrap();
    assert!(Arc::ptr_eq(&first, &get("watch", "aa11").unwrap()));
    assert_eq!(counts(), (2, 2));
    assert!(!Arc::ptr_eq(&second, &get("guild", "bb22").unwrap()));
    assert!(Arc::ptr_eq(&second, &get("watch", "bb22").unwrap()));
    assert_eq!(counts(), (3, 3));
    assert!(!Arc::ptr_eq(&first, &get("watch", "aa11").unwrap()));
    assert_eq!(counts(), (4, 4));

    reader.bad.set(true);
    assert!(get("watch", "cc33").unwrap_err().contains("bad object"));
    let rebuilt = get("watch", "cc33").unwrap();
    assert!(Arc::ptr_eq(&rebuilt, &get("watch", "cc33").unwrap()));
    assert_eq!(counts(), (6, 6));

    let small = |limit| {
        Mutex::new(Cache {
            limit,
            ..Cache::default()
        })
    };
    let tiny = small(first.bytes - 1);
    let build = |limit| index(&reader, "aa11", limit);
    let error = cached(&tiny, Path::new("watch"), "aa11", build).unwrap_err();
    assert!(error.contains("byte limit"));
    assert!(tiny.lock().unwrap().entries.is_empty());
    let one = small(first.bytes);
    for commit in ["aa11", "bb22"] {
        cached(&one, Path::new("watch"), commit, build).unwrap();
    }
    let one = one.lock().unwrap();
    assert_eq!(one.bytes, first.bytes);
    assert_eq!(one.entries.len(), 1);
    assert_eq!(one.entries[0].commit, "bb22");
    let huge = format!("100644 blob abcd {}\twatch.js", BATCH + 1);
    assert!(blob(huge.as_bytes()).is_err());
}
