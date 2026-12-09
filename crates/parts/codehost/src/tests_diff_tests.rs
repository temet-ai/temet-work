use super::*;

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

/// A listed change: its kind, its path and its text.
type Listed = (TestChangeKind, String, String);

fn listed(diff: &str) -> Vec<Listed> {
    test_changes(&watch(), diff)
        .into_iter()
        .map(|c| {
            assert_eq!(c.repo, watch());
            (c.kind, c.path, c.text)
        })
        .collect()
}

fn entry(kind: TestChangeKind, path: &str, text: &str) -> Listed {
    (kind, path.into(), text.into())
}

use TestChangeKind::{AssertionRemoved, TestRemoved, TestSkipped};

/// Deletes `ankh_morpork_watch_counts_patrols` from tests/watch.rs, its
/// attribute left as context on the next test as git shows it, and an
/// `assert_eq!` from the test that stays.
const DELETES_A_TEST_AND_AN_ASSERTION: &str = "\
diff --git a/tests/watch.rs b/tests/watch.rs
index 1111111..2222222 100644
--- a/tests/watch.rs
+++ b/tests/watch.rs
@@ -1,16 +1,10 @@
 use watch::rota;

 #[test]
-fn ankh_morpork_watch_counts_patrols() {
-    assert!(rota::patrols() > 0);
-}
-
-#[test]
 fn the_bell_rings_at_midnight() {
     let bell = rota::bell();
-    assert_eq!(bell.hour(), 0);
     assert!(bell.rings());
 }
";

#[test]
fn each_diff_lists_its_removed_tests_and_assertions_and_its_added_skips() {
    let cases: Vec<(&str, &str, Vec<Listed>)> = vec![
        (
            "a deleted test and a removed assertion are listed by name and line",
            DELETES_A_TEST_AND_AN_ASSERTION,
            vec![
                entry(
                    TestRemoved,
                    "tests/watch.rs",
                    "ankh_morpork_watch_counts_patrols",
                ),
                entry(
                    AssertionRemoved,
                    "tests/watch.rs",
                    "assert!(rota::patrols() > 0);",
                ),
                entry(
                    AssertionRemoved,
                    "tests/watch.rs",
                    "assert_eq!(bell.hour(), 0);",
                ),
            ],
        ),
        (
            "deleting one test and adding another lists the deleted one",
            "\
diff --git a/src/rota.rs b/src/rota.rs
index 1111111..2222222 100644
--- a/src/rota.rs
+++ b/src/rota.rs
@@ -10,8 +10,8 @@ mod tests {
     use super::*;

-    #[test]
-    fn the_day_shift_starts_at_dawn() {
-        assert_eq!(start(Shift::Day), 6);
+    #[tokio::test]
+    async fn the_night_shift_starts_at_dusk() {
+        assert_eq!(start(Shift::Night), 18);
     }
 }
",
            vec![
                entry(TestRemoved, "src/rota.rs", "the_day_shift_starts_at_dawn"),
                entry(
                    AssertionRemoved,
                    "src/rota.rs",
                    "assert_eq!(start(Shift::Day), 6);",
                ),
            ],
        ),
        (
            "a test moved to another file is not listed",
            "\
diff --git a/tests/watch.rs b/tests/watch.rs
index 1111111..2222222 100644
--- a/tests/watch.rs
+++ b/tests/watch.rs
@@ -1,6 +1,2 @@
 use watch::rota;

-#[test]
-fn the_bell_rings_at_midnight() {
-    assert!(rota::bell().rings());
-}
diff --git a/tests/bell.rs b/tests/bell.rs
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/tests/bell.rs
@@ -0,0 +1,5 @@
+use watch::rota;
+
+#[test]
+fn the_bell_rings_at_midnight() {
+    assert!(rota::bell().rings());
+}
",
            vec![],
        ),
        (
            "a renamed test file with its tests unchanged lists nothing",
            "\
diff --git a/tests/watch.rs b/tests/night_watch.rs
similarity 80%
rename from tests/watch.rs
rename to tests/night_watch.rs
index 1111111..2222222 100644
--- a/tests/watch.rs
+++ b/tests/night_watch.rs
@@ -1,4 +1,4 @@
-use watch::rota;
+use night_watch::rota;
 #[test]
 fn the_bell_rings_at_midnight() {
-    assert!(rota::bell().rings());
+    assert!(rota::bell().rings());
",
            vec![],
        ),
        (
            "an assertion removed outside a test in a source file is not listed and debug asserts never are",
            "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,6 +3,4 @@
 pub fn patrols(n: usize) -> usize {
-    assert!(n > 0);
-    debug_assert!(n < 100);
     n * 2
 }
diff --git a/tests/watch.rs b/tests/watch.rs
index 1111111..2222222 100644
--- a/tests/watch.rs
+++ b/tests/watch.rs
@@ -3,5 +3,4 @@
 #[test]
 fn patrols_double() {
-    debug_assert!(watch::patrols(2) == 4);
     assert_eq!(watch::patrols(2), 4);
 }
",
            vec![],
        ),
        (
            "a removed python test and an added skip are listed",
            "\
diff --git a/watch/test_rota.py b/watch/test_rota.py
index 1111111..2222222 100644
--- a/watch/test_rota.py
+++ b/watch/test_rota.py
@@ -1,12 +1,8 @@
 import pytest


-def test_patrols_counted():
-    assert rota.patrols() == 3
-
-
+@pytest.mark.skip(reason=\"the bell is broken\")
 def test_bell_rings():
-    self.assertTrue(rota.bell().rings())
     assert rota.bell()
",
            vec![
                entry(TestRemoved, "watch/test_rota.py", "test_patrols_counted"),
                entry(
                    AssertionRemoved,
                    "watch/test_rota.py",
                    "assert rota.patrols() == 3",
                ),
                entry(
                    TestSkipped,
                    "watch/test_rota.py",
                    "@pytest.mark.skip(reason=\"the bell is broken\")",
                ),
                entry(
                    AssertionRemoved,
                    "watch/test_rota.py",
                    "self.assertTrue(rota.bell().rings())",
                ),
            ],
        ),
        (
            "an added ignore and a pytest skip call are listed and other files are not read",
            "\
diff --git a/src/bell.rs b/src/bell.rs
index 1111111..2222222 100644
--- a/src/bell.rs
+++ b/src/bell.rs
@@ -20,6 +20,7 @@ mod tests {
     #[test]
+    #[ignore = \"flaky at midnight\"]
     fn rings_on_the_hour() {
         assert!(ring(12));
     }
diff --git a/conftest.py b/conftest.py
index 1111111..2222222 100644
--- a/conftest.py
+++ b/conftest.py
@@ -1,2 +1,3 @@
 def setup():
+    pytest.skip(\"no bell\")
     pass
diff --git a/docs/watch.md b/docs/watch.md
index 1111111..2222222 100644
--- a/docs/watch.md
+++ b/docs/watch.md
@@ -1,3 +1,2 @@
-#[test]
-fn not_code() { assert!(true) }
+#[ignore]
",
            vec![
                entry(
                    TestSkipped,
                    "src/bell.rs",
                    "#[ignore = \"flaky at midnight\"]",
                ),
                entry(TestSkipped, "conftest.py", "pytest.skip(\"no bell\")"),
            ],
        ),
        (
            "a deleted test file lists each test under its old path",
            "\
diff --git a/tests/gate.rs b/tests/gate.rs
deleted file mode 100644
index 1111111..0000000
--- a/tests/gate.rs
+++ /dev/null
@@ -1,4 +0,0 @@
-#[test]
-fn the_gate_shuts_at_dusk() {
-    assert!(gate::shut(18));
-}
",
            vec![
                entry(TestRemoved, "tests/gate.rs", "the_gate_shuts_at_dusk"),
                entry(
                    AssertionRemoved,
                    "tests/gate.rs",
                    "assert!(gate::shut(18));",
                ),
            ],
        ),
        (
            "removed tokio and path tests and removed assert ne and assert matches are listed",
            "\
diff --git a/tests/night.rs b/tests/night.rs
index 1111111..2222222 100644
--- a/tests/night.rs
+++ b/tests/night.rs
@@ -1,18 +1,9 @@
 use watch::rota;

-#[tokio::test]
-async fn the_night_watch_turns_out() {
-    assert!(rota::turn_out().await);
-}
-
-#[async_std::test(flavor = \"multi_thread\")]
-async fn the_lamps_are_lit() {
-    assert!(rota::lamps().await);
-}
-
 #[test]
 fn the_gate_is_watched() {
-    assert_ne!(rota::gate(), Gate::Open);
-    assert_matches!(rota::guard(), Guard::Nobby);
     assert!(rota::watched());
 }
",
            vec![
                entry(TestRemoved, "tests/night.rs", "the_night_watch_turns_out"),
                entry(
                    AssertionRemoved,
                    "tests/night.rs",
                    "assert!(rota::turn_out().await);",
                ),
                entry(TestRemoved, "tests/night.rs", "the_lamps_are_lit"),
                entry(
                    AssertionRemoved,
                    "tests/night.rs",
                    "assert!(rota::lamps().await);",
                ),
                entry(
                    AssertionRemoved,
                    "tests/night.rs",
                    "assert_ne!(rota::gate(), Gate::Open);",
                ),
                entry(
                    AssertionRemoved,
                    "tests/night.rs",
                    "assert_matches!(rota::guard(), Guard::Nobby);",
                ),
            ],
        ),
        (
            "added unittest skips and pytest skipifs are listed",
            "\
diff --git a/watch/test_bell.py b/watch/test_bell.py
index 1111111..2222222 100644
--- a/watch/test_bell.py
+++ b/watch/test_bell.py
@@ -1,9 +1,12 @@
 import unittest


 class BellTest(unittest.TestCase):
+    @unittest.skip(\"the bell is broken\")
     def test_rings(self):
         self.assertTrue(bell.rings())

+    @unittest.skipIf(sys.platform == \"win32\", \"no bell on Klatch\")
+    @pytest.mark.skipif(not bell.loud(), reason=\"quiet bell\")
     def test_rings_loudly(self):
         self.assertTrue(bell.loud())
",
            vec![
                entry(
                    TestSkipped,
                    "watch/test_bell.py",
                    "@unittest.skip(\"the bell is broken\")",
                ),
                entry(
                    TestSkipped,
                    "watch/test_bell.py",
                    "@unittest.skipIf(sys.platform == \"win32\", \"no bell on Klatch\")",
                ),
                entry(
                    TestSkipped,
                    "watch/test_bell.py",
                    "@pytest.mark.skipif(not bell.loud(), reason=\"quiet bell\")",
                ),
            ],
        ),
        (
            "a removed test attribute over a function that stays lists the function",
            "\
diff --git a/src/rota.rs b/src/rota.rs
index 1111111..2222222 100644
--- a/src/rota.rs
+++ b/src/rota.rs
@@ -10,6 +10,5 @@ mod tests {
     use super::*;

-    #[test]
     fn kept() {
         assert!(rota::kept());
     }
diff --git a/src/bell.rs b/src/bell.rs
index 1111111..2222222 100644
--- a/src/bell.rs
+++ b/src/bell.rs
@@ -4,4 +4,4 @@ mod tests {
-    #[test]
-    fn rings() {
+    fn rings() -> bool {
         bell::rings()
     }
",
            vec![
                entry(TestRemoved, "src/rota.rs", "kept"),
                entry(TestRemoved, "src/bell.rs", "rings"),
            ],
        ),
        (
            "a test attribute replaced by another over the same function lists nothing",
            "\
diff --git a/src/rota.rs b/src/rota.rs
index 1111111..2222222 100644
--- a/src/rota.rs
+++ b/src/rota.rs
@@ -10,6 +10,6 @@ mod tests {
     use super::*;

-    #[test]
+    #[tokio::test]
     async fn kept() {
         assert!(rota::kept().await);
     }
",
            vec![],
        ),
        (
            "a diff with no test change lists nothing",
            "\
diff --git a/src/rota.rs b/src/rota.rs
index 1111111..2222222 100644
--- a/src/rota.rs
+++ b/src/rota.rs
@@ -1 +1 @@
-pub fn rota() -> &'static str { \"day\" }
+pub fn rota() -> &'static str { \"night\" }
",
            vec![],
        ),
        ("a diff with no test change lists nothing", "", vec![]),
    ];
    for (name, diff, want) in cases {
        assert_eq!(listed(diff), want, "{name}");
    }
}
