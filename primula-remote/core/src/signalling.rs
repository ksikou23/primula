use gst_plugin_webrtc_signalling::{
    handlers::Handler,
    server::{
        Server,
        async_tungstenite::tungstenite::{
            handshake::server::{ErrorResponse, Request, Response},
            http::{StatusCode, header::AUTHORIZATION},
        },
    },
};
use std::{
    error::Error,
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    sync::{Arc, mpsc},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener as AsyncListener, runtime::Runtime, sync::Semaphore};

/// Failures in a row after which a listener is given up, and the wait after each.
const MAX_ACCEPT_FAILURES: u32 = 10;
const ACCEPT_RETRY_INTERVAL: Duration = Duration::from_millis(200);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Signalling {
    runtime: Option<Runtime>,
    pub port: u16,
    secret: Arc<str>,
    errors: mpsc::Receiver<String>,
}

fn authorize(
    request: &Request,
    response: Response,
    secret: &str,
) -> Result<Response, ErrorResponse> {
    let mut headers = request.headers().get_all(AUTHORIZATION).iter();
    let expected = format!("Bearer {secret}");
    let valid = headers.next().is_some_and(|value| {
        value.as_bytes().len() == expected.len()
            && bool::from(value.as_bytes().ct_eq(expected.as_bytes()))
    }) && headers.next().is_none()
        && request.uri().path() == "/"
        && request.uri().query().is_none();
    if valid {
        Ok(response)
    } else {
        let mut error = ErrorResponse::new(None);
        *error.status_mut() = StatusCode::FORBIDDEN;
        Err(error)
    }
}

/// Accepts a connection. A single one can fail, such as when the client leaves before it is
/// accepted, which must not end the server.
pub(crate) async fn accept<T, F: Future<Output = std::io::Result<T>>>(
    mut next: impl FnMut() -> F,
) -> std::io::Result<T> {
    let mut failures = 0;
    loop {
        match next().await {
            Err(error) if failures + 1 < MAX_ACCEPT_FAILURES => {
                failures += 1;
                eprintln!("Failed to accept a connection: {error}");
                tokio::time::sleep(ACCEPT_RETRY_INTERVAL).await;
            }
            result => return result,
        }
    }
}

impl Signalling {
    pub fn start(port: u16) -> Result<Self, Box<dyn Error>> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("Failed to generate signalling secret: {error}"))?;
        let secret: Arc<str> = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
            .into();
        // Only loopback, so devices reach signalling through the relay in `remote_server`, which
        // authenticates and audits them. Listening on another address would let devices bypass
        // it: record their actual peer address in the audit log then.
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (error_tx, errors) = mpsc::channel();
        {
            let _guard = runtime.enter();
            let listener = AsyncListener::from_std(listener)?;
            let server = Server::spawn(Handler::new);
            let secret = Arc::clone(&secret);
            runtime.spawn(async move {
                let pending = Arc::new(Semaphore::new(16));
                loop {
                    let stream = match accept(|| listener.accept()).await {
                        Ok((stream, _)) => stream,
                        Err(error) => {
                            let _ = error_tx.send(format!("Signalling listener failed: {error}"));
                            break;
                        }
                    };
                    let Ok(permit) = Arc::clone(&pending).try_acquire_owned() else {
                        continue;
                    };
                    let mut server = server.clone();
                    let secret = Arc::clone(&secret);
                    tokio::spawn(async move {
                        let callback = move |request: &Request, response: Response| {
                            authorize(request, response, &secret)
                        };
                        match tokio::time::timeout(
                            HANDSHAKE_TIMEOUT,
                            server.accept_hdr_async(stream, callback),
                        )
                        .await
                        {
                            Ok(Ok(_)) => {}
                            Ok(Err(_)) => eprintln!("Signalling connection rejected or failed"),
                            Err(_) => eprintln!("Signalling handshake timed out"),
                        }
                        drop(permit);
                    });
                }
            });
        }
        Ok(Self {
            runtime: Some(runtime),
            port,
            secret,
            errors,
        })
    }

    pub fn token(&self) -> &str {
        &self.secret
    }

    pub fn check(&self) -> Result<(), Box<dyn Error>> {
        match self.errors.try_recv() {
            Ok(error) => Err(error.into()),
            Err(mpsc::TryRecvError::Disconnected) => Err("Signalling listener stopped".into()),
            Err(mpsc::TryRecvError::Empty) => Ok(()),
        }
    }

    pub fn stop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Signalling {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use gst_plugin_webrtc_signalling::server::async_tungstenite::{
        tokio::connect_async,
        tungstenite::{
            Error,
            client::IntoClientRequest,
            http::{HeaderValue, header::AUTHORIZATION},
        },
    };

    #[test]
    fn accepting_survives_single_failures_but_not_a_broken_listener() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let accept_after = |failures: u32| {
            let mut calls = 0;
            runtime.block_on(accept(|| {
                calls += 1;
                std::future::ready(if calls > failures {
                    Ok(calls)
                } else {
                    Err(std::io::ErrorKind::ConnectionReset.into())
                })
            }))
        };
        assert_eq!(accept_after(2).unwrap(), 3);
        assert!(accept_after(MAX_ACCEPT_FAILURES).is_err());
    }

    #[test]
    fn signalling_requires_the_random_secret() {
        let server = Signalling::start(0).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
                    let url = format!("ws://127.0.0.1:{}", server.port);
                    let missing = connect_async(&url).await.unwrap_err();
                    assert!(matches!(missing, Error::Http(response) if response.status() == StatusCode::FORBIDDEN));

                    let mut wrong = url.as_str().into_client_request().unwrap();
                    wrong.headers_mut().insert(AUTHORIZATION, HeaderValue::from_static("Bearer incorrect"));
                    let rejected = connect_async(wrong).await.unwrap_err();
                    assert!(matches!(rejected, Error::Http(response) if response.status() == StatusCode::FORBIDDEN));

                    let mut valid = url.as_str().into_client_request().unwrap();
                    valid.headers_mut().insert(
                        AUTHORIZATION,
                        HeaderValue::from_str(&format!("Bearer {}", server.token())).unwrap(),
                    );
                    let (mut socket, _) = connect_async(valid).await.unwrap();
                    let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                        .await.unwrap().unwrap().unwrap();
                    let welcome: serde_json::Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                    assert_eq!(welcome["type"], "welcome");
                    socket.close(None).await.unwrap();
                });
        server.check().unwrap();
    }
}
