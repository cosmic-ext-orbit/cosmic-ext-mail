// SPDX-License-Identifier: GPL-3.0-only

use blitz_traits::net::{Bytes, DataUriNetProvider, Method, NetHandler, NetProvider, Request};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::Notify;

#[derive(Clone, Default)]
pub(super) struct WakeSignal(Arc<Notify>);

impl WakeSignal {
    pub(super) fn wake(&self) {
        self.0.notify_one();
    }

    pub(super) async fn notified(&self) {
        self.0.notified().await;
    }
}

impl Hash for WakeSignal {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

pub(super) struct MailNet {
    data: DataUriNetProvider,
    remote_images: bool,
    wake: WakeSignal,
    loaded: Arc<AtomicBool>,
}

impl MailNet {
    pub(super) fn shared(
        remote_images: bool,
        wake: WakeSignal,
        loaded: Arc<AtomicBool>,
    ) -> Arc<dyn NetProvider> {
        Arc::new(Self {
            data: DataUriNetProvider::default(),
            remote_images,
            wake,
            loaded,
        })
    }
}

struct Notifying {
    inner: Box<dyn NetHandler>,
    wake: WakeSignal,
    loaded: Arc<AtomicBool>,
}

impl NetHandler for Notifying {
    fn bytes(self: Box<Self>, resolved_url: String, bytes: Bytes) {
        self.inner.bytes(resolved_url, bytes);
        self.loaded.store(true, Ordering::Release);
        self.wake.wake();
    }

    fn error(self: Box<Self>, url: String, error: String) {
        self.inner.error(url, error);
    }
}

fn fetch_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mail-images")
            .enable_all()
            .build()
            .expect("image download runtime")
    })
}

fn fetch_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("cosmic-ext-mail/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_default()
    })
}

impl NetProvider for MailNet {
    fn fetch(&self, doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let handler = Box::new(Notifying {
            inner: handler,
            wake: self.wake.clone(),
            loaded: self.loaded.clone(),
        });
        match request.url.scheme() {
            "data" => self.data.fetch(doc_id, request, handler),
            "http" | "https" if self.remote_images && request.method == Method::GET => {
                let url = request.url;
                fetch_runtime().spawn(async move {
                    let result = async {
                        let response = fetch_client()
                            .get(url.clone())
                            .send()
                            .await?
                            .error_for_status()?;
                        response.bytes().await
                    }
                    .await;
                    match result {
                        Ok(bytes) => handler.bytes(url.to_string(), bytes),
                        Err(error) => handler.error(url.to_string(), error.to_string()),
                    }
                });
            }
            _ => {}
        }
    }
}
