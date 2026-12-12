//! Reconnect a failed store follower from the last page delivered to the loop.

use store::contract::{Cursor, Follower, Update};
use tokio::sync::mpsc;

use crate::daemon::Input;
use crate::retry::Retry;
use crate::writer::Keep;

struct Reader {
    keep: Keep,
    from: Cursor,
    follower: Option<Box<dyn Follower>>,
}

impl Reader {
    fn new(keep: Keep, from: Cursor) -> Result<Self, String> {
        let follower = Some(keep.follow(from)?);
        Ok(Self {
            keep,
            from,
            follower,
        })
    }

    async fn next(&mut self) -> Result<Update, String> {
        if self.follower.is_none() {
            self.follower = Some(self.keep.follow(self.from)?);
        }
        match self
            .follower
            .as_mut()
            .expect("opened above")
            .next_update()
            .await
        {
            Ok(update) => {
                if let Update::Events(page) = &update {
                    self.from = page.next;
                }
                Ok(update)
            }
            Err(e) => {
                self.follower = None;
                Err(e.to_string())
            }
        }
    }
}

pub(crate) fn start(keep: Keep, from: Cursor, tx: mpsc::Sender<Input>) -> Result<(), String> {
    let mut reader = Reader::new(keep, from)?;
    tokio::spawn(async move {
        let mut retry = Retry::default();
        loop {
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = reader.next() => result,
            };
            match result {
                Ok(update) => {
                    if retry.succeeded(crate::daemon::now_ms(), 0)
                        && tx
                            .send(Input::Problem {
                                key: "store-follow",
                                why: None,
                            })
                            .await
                            .is_err()
                    {
                        return;
                    }
                    let (input, last) = match update {
                        Update::Events(page) => {
                            let last = page.unread.is_some();
                            (Input::Followed(page), last)
                        }
                        Update::Progress {
                            origin,
                            transitions,
                        } => (
                            Input::Progress {
                                origin,
                                transitions,
                            },
                            false,
                        ),
                    };
                    if tx.send(input).await.is_err() || last {
                        return;
                    }
                }
                Err(e) => {
                    let now = crate::daemon::now_ms();
                    let why = retry.failed(now, 1_000, 60_000, &e);
                    eprintln!("temet-workd: following the store: {why}");
                    if tx
                        .send(Input::Problem {
                            key: "store-follow",
                            why: Some(why),
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                    tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(retry.next_ms.saturating_sub(now))) => {}
                    }
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use store::contract::{Call, Page, Store, StoreError};
    use temet_work_core::{Batch, Loaded};

    struct BrokenFollower(VecDeque<Result<Page, StoreError>>);
    impl Follower for BrokenFollower {
        fn next(&mut self) -> Call<'_, Result<Page, StoreError>> {
            let result = self
                .0
                .pop_front()
                .unwrap_or_else(|| Err(StoreError("ended follower".into())));
            Box::pin(async move { result })
        }
    }
    #[derive(Default)]
    struct Pages {
        opened: Mutex<Vec<Cursor>>,
        readers: Mutex<VecDeque<BrokenFollower>>,
    }
    impl Store for Pages {
        fn events_after(
            &self,
            _: Cursor,
            _: Vec<String>,
            _: usize,
        ) -> Call<'_, Result<Page, StoreError>> {
            Box::pin(async { Ok(Page::default()) })
        }

        fn load(&self) -> Call<'_, Result<Loaded, StoreError>> {
            Box::pin(async { Ok(Loaded::default()) })
        }
        fn commit(&self, _: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
            Box::pin(async { Ok(()) })
        }
        fn follow(&self, from: Cursor, _: Vec<String>) -> Result<Box<dyn Follower>, StoreError> {
            self.opened.lock().unwrap().push(from);
            self.readers
                .lock()
                .unwrap()
                .pop_front()
                .map(|r| Box::new(r) as Box<dyn Follower>)
                .ok_or_else(|| StoreError("cannot reconnect".into()))
        }
    }

    #[tokio::test]
    async fn broken_followers_are_reopened_from_the_last_page_without_skipping_events() {
        let first = Cursor {
            xid: 7,
            position: 12,
        };
        let second = Cursor {
            xid: 8,
            position: 13,
        };
        let pages = Arc::new(Pages::default());
        pages.readers.lock().unwrap().extend([
            BrokenFollower(
                [Ok(Page {
                    next: first,
                    ..Page::default()
                })]
                .into(),
            ),
            BrokenFollower([Err(StoreError("connection refused".into()))].into()),
            BrokenFollower(
                [Ok(Page {
                    next: second,
                    ..Page::default()
                })]
                .into(),
            ),
        ]);
        let mut reader = Reader::new(Keep::store(pages.clone()), Cursor::default()).unwrap();
        assert!(matches!(reader.next().await.unwrap(), Update::Events(page) if page.next == first));
        assert!(reader.next().await.is_err());
        assert!(reader.next().await.is_err());
        assert!(
            matches!(reader.next().await.unwrap(), Update::Events(page) if page.next == second)
        );
        assert_eq!(
            *pages.opened.lock().unwrap(),
            [Cursor::default(), first, first]
        );
        assert!(reader.next().await.is_err());
        assert!(
            reader.next().await.is_err(),
            "a failed reopen stays retryable"
        );
        assert_eq!(reader.from, second);
    }
}
