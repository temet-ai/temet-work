//! GitHub, as temet-work's tracker ([`tracker`]), code host ([`codehost`]) and
//! mirror ([`mirror`]), all calling GitHub's REST API through one client, [`rest`].
//! Each part GitHub serves is a feature of its name.

use std::sync::Arc;

pub mod channel;
pub mod rest;

#[cfg(any(feature = "codehost", feature = "mirror"))]
mod actions;

#[cfg(any(feature = "codehost", feature = "tracker"))]
mod conversation;

#[cfg(feature = "codehost")]
pub mod codehost;
#[cfg(feature = "mirror")]
pub mod mirror;
#[cfg(feature = "tracker")]
pub mod tracker;

#[cfg(all(
    any(test, feature = "fixture"),
    any(feature = "tracker", feature = "codehost")
))]
pub mod fixture;

pub use channel::Channels;
pub use rest::Api;

#[cfg(all(feature = "tracker", feature = "mirror"))]
trait Listings: Send + Sync {
    fn issues(&self, repo: &str, items: &[serde_json::Value]);
    fn milestones(&self, repo: &str, items: &[serde_json::Value]);
}

/// GitHub's REST API and webhook channels, made once and shared by its
/// tracker and code-host services: one HTTP client with one pool of
/// connections and one store of answers by ETag, on the runtime it is made in.
pub struct GitHub {
    #[cfg(feature = "mirror")]
    rows: Arc<mirror::Rows>,
    /// The API, or why there is none, as in the sandbox.
    api: Result<Arc<Api>, String>,
    channels: Option<Arc<Channels>>,
    /// The host the web addresses name, from `GH_HOST`.
    host: String,
}

impl GitHub {
    /// GitHub as the daemon's environment names it ([`Api::from_env`]), with its
    /// channels ([`Channels::from_env`]) on the API's client. In the sandbox it calls
    /// nothing and follows nothing.
    pub fn from_env() -> Self {
        let api = Api::from_env().map(Arc::new).map_err(|e| e.to_string());
        let channels = match &api {
            Ok(api) => Channels::from_env().sharing(api),
            Err(_) => Channels::from_env(),
        };
        Self {
            #[cfg(feature = "mirror")]
            rows: Arc::default(),
            api,
            channels: Some(Arc::new(channels)),
            host: std::env::var("GH_HOST").unwrap_or_default(),
        }
    }

    /// GitHub at `api`, following channels on `channels` when given.
    pub fn with(api: Api, channels: Option<Channels>) -> Self {
        let api = Arc::new(api);
        Self {
            #[cfg(feature = "mirror")]
            rows: Arc::default(),
            channels: channels.map(|c| Arc::new(c.sharing(&api))),
            api: Ok(api),
            host: String::new(),
        }
    }

    /// The tracker service on this API and these channels.
    #[cfg(feature = "tracker")]
    pub fn tracker(&self) -> tracker::GitHub {
        let tracker = tracker::GitHub::on(self.api.clone(), self.channels.clone()).host(&self.host);
        #[cfg(feature = "mirror")]
        let tracker = tracker.listings(self.rows.clone());
        tracker
    }

    /// The mirror service on this API and these channels.
    #[cfg(feature = "mirror")]
    pub fn mirror(&self) -> mirror::GitHub {
        mirror::GitHub::on(self.api.clone(), self.channels.clone())
            .host(&self.host)
            .rows(self.rows.clone())
    }

    /// The code-host service on this API and these channels.
    #[cfg(feature = "codehost")]
    pub fn codehost(&self) -> codehost::GitHub {
        codehost::GitHub::on(self.api.clone(), self.channels.clone()).host(&self.host)
    }
}

/// Polls `future` on this thread until it is ready, parking between polls:
/// for tests, which call the services' futures in place.
#[cfg(test)]
pub(crate) fn wait<F: std::future::Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(out) => return out,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}
