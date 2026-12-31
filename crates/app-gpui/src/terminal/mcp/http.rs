//! Stateless Streamable HTTP. Bind an ephemeral loopback port and
//! issue a new bearer token each time the user enables the listener.
use super::{LEGACY, MAX_REQUEST, MODERN, dispatch, error, metadata_version, server, unsupported};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode as Status,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::{convert::Infallible, io, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    runtime::{Builder, Runtime},
    sync::{Semaphore, mpsc},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

type ResponseBody = Response<Full<Bytes>>;

struct Auth {
    host: String,
    token: String,
}

pub(in crate::terminal) struct Endpoint {
    pub(super) activity: super::Activity,
    auth: Arc<Auth>,
    _runtime: Runtime,
}

impl Endpoint {
    pub(super) fn start() -> io::Result<(Self, mpsc::Receiver<server::Request>)> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let listener = runtime.block_on(TcpListener::bind(("127.0.0.1", 0)))?;
        let auth = Arc::new(Auth {
            host: listener.local_addr()?.to_string(),
            token: Uuid::new_v4().simple().to_string(),
        });
        let (tx, rx) = mpsc::channel(16);
        let shared = auth.clone();
        runtime.spawn(async move {
            let limit = Arc::new(Semaphore::new(32));
            while let Ok((socket, _)) = listener.accept().await {
                let Ok(permit) = limit.clone().try_acquire_owned() else {
                    continue;
                };
                let auth = shared.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let finished = CancellationToken::new();
                    let _end = finished.drop_guard_ref();
                    let service = service_fn(|req| async {
                        Ok::<_, Infallible>(respond(req, &auth, &tx, &finished).await)
                    });
                    let conn = http1::Builder::new()
                        .keep_alive(false)
                        .serve_connection(TokioIo::new(socket), service);
                    let _ = tokio::time::timeout(Duration::from_secs(8), conn).await;
                });
            }
        });
        Ok((
            Self {
                activity: Default::default(),
                auth,
                _runtime: runtime,
            },
            rx,
        ))
    }

    pub(in crate::terminal) fn url(&self) -> String {
        format!("http://{}/mcp", self.auth.host)
    }

    pub(in crate::terminal) fn token(&self) -> &str {
        &self.auth.token
    }
}

fn empty(status: Status) -> ResponseBody {
    Response::builder()
        .status(status)
        .header("Cache-Control", "no-store")
        .body(Full::default())
        .unwrap()
}

fn json(status: Status, data: Value) -> ResponseBody {
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .header("Cache-Control", "no-store")
        .body(Full::new(Bytes::from(data.to_string())))
        .unwrap()
}

fn matches_name(value: &str, expected: &str) -> bool {
    if let Some(encoded) = value
        .strip_prefix("=?base64?")
        .and_then(|v| v.strip_suffix("?="))
    {
        STANDARD
            .decode(encoded)
            .is_ok_and(|b| b == expected.as_bytes())
    } else {
        value == expected
    }
}

fn validate(headers: &HeaderMap, req: &Value) -> Result<&'static str, Value> {
    let get = |name: &str| headers.get(name).and_then(|h| h.to_str().ok());
    let header = get("mcp-protocol-version");
    let body = metadata_version(req);
    let id = &req["id"];
    if let Some(version) = header.or(body)
        && !LEGACY.contains(&version)
        && version != MODERN
    {
        return Err(unsupported(id, version));
    }
    if body.is_some() || header == Some(MODERN) {
        let method = req["method"].as_str();
        let name = match method {
            Some("tools/call" | "prompts/get") => req["params"]["name"].as_str(),
            Some("resources/read") => req["params"]["uri"].as_str(),
            _ => None,
        };
        if body != Some(MODERN)
            || header != body
            || get("mcp-method") != method
            || name.is_some_and(|n| !get("mcp-name").is_some_and(|v| matches_name(v, n)))
        {
            return Err(error(id, -32020, "MCP header mismatch"));
        }
        return Ok(MODERN);
    }
    Ok(LEGACY
        .into_iter()
        .find(|&v| Some(v) == header)
        .unwrap_or("2025-03-26"))
}

async fn respond(
    req: Request<Incoming>,
    auth: &Auth,
    tx: &mpsc::Sender<server::Request>,
    finished: &CancellationToken,
) -> ResponseBody {
    let (parts, body) = req.into_parts();
    let headers = &parts.headers;
    if headers.get("host").is_none_or(|h| h != auth.host.as_str())
        || headers
            .get_all("origin")
            .iter()
            .any(|h| h != format!("http://{}", auth.host).as_str())
    {
        return empty(Status::FORBIDDEN);
    }
    if parts
        .uri
        .path_and_query()
        .is_none_or(|p| p.as_str() != "/mcp")
    {
        return empty(Status::NOT_FOUND);
    }
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
    if !token.is_some_and(|(_, t)| bool::from(auth.token.as_bytes().ct_eq(t.as_bytes()))) {
        let mut res = empty(Status::UNAUTHORIZED);
        res.headers_mut()
            .insert("www-authenticate", "Bearer".parse().unwrap());
        return res;
    }
    if parts.method != Method::POST {
        let mut res = empty(Status::METHOD_NOT_ALLOWED);
        res.headers_mut().insert("allow", "POST".parse().unwrap());
        return res;
    }
    if !headers
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| {
            s.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
    {
        return empty(Status::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(data) = Limited::new(body, MAX_REQUEST as usize).collect().await else {
        return empty(Status::PAYLOAD_TOO_LARGE);
    };
    let Ok(req) = serde_json::from_slice::<Value>(&data.to_bytes()) else {
        return json(
            Status::BAD_REQUEST,
            error(&Value::Null, -32700, "Parse error"),
        );
    };
    let version = match validate(headers, &req) {
        Ok(v) => v,
        Err(err) => return json(Status::BAD_REQUEST, err),
    };
    let mut legacy = (version != MODERN).then_some(version);
    let Some(response) = dispatch(req, &mut legacy, async |tool| {
        server::invoke(tx, tool, finished).await
    })
    .await
    else {
        return empty(Status::ACCEPTED);
    };
    let status = match response["error"]["code"].as_i64() {
        Some(-32601) if version == MODERN => Status::NOT_FOUND,
        Some(-32600 | -32022) => Status::BAD_REQUEST,
        _ => Status::OK,
    };
    json(status, response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::mcp::{Tool, VERSION_KEY};
    use serde_json::json;
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    fn request(endpoint: &Endpoint, method: &str, extra: &str, data: Value) -> (u16, String) {
        let host = &endpoint.auth.host;
        let mut socket = TcpStream::connect(host).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let body = data.to_string();
        let size = body.len();
        write!(socket,"{method} /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {size}\r\n{extra}\r\n{body}").unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (
            head.split_whitespace().nth(1).unwrap().parse().unwrap(),
            body.into(),
        )
    }

    #[test]
    fn loopback_enforces_token_origin_and_shutdown() {
        let (endpoint, mut rx) = Endpoint::start().unwrap();
        assert!(endpoint.url().starts_with("http://127.0.0.1:"));
        let token = endpoint.token().to_string();
        for kind in [super::super::Config::Token, super::super::Config::Url] {
            let preview = kind.preview(Some(&endpoint)).unwrap();
            assert!(preview.contains(&endpoint.url()));
            assert!(!preview.contains(&token));
        }
        let auth = format!("Authorization: Bearer {token}\r\n");
        let call =
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_sessions"}});
        for (method, headers, status) in [
            ("POST", "".into(), 401),
            ("POST", "Authorization: Bearer invalid\r\n".into(), 401),
            (
                "POST",
                format!("{auth}Origin: https://example.com\r\n"),
                403,
            ),
            ("GET", auth.clone(), 405),
            (
                "POST",
                format!("{auth}MCP-Protocol-Version: invalid\r\n"),
                400,
            ),
        ] {
            assert_eq!(request(&endpoint, method, &headers, call.clone()).0, status);
        }
        assert!(rx.try_recv().is_err());
        let note = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert_eq!(
            request(&endpoint, "POST", &auth, note),
            (202, String::new())
        );
        let host = endpoint.auth.host.clone();
        drop(endpoint);
        assert!(TcpStream::connect(host).is_err());
        let (fresh, _) = Endpoint::start().unwrap();
        assert_ne!(fresh.token(), token);
        assert_eq!(request(&fresh, "POST", &auth, call).0, 401);
    }

    #[test]
    fn stateless_requests_validate_headers_before_calling_workspace() {
        let (endpoint, mut rx) = Endpoint::start().unwrap();
        let auth = format!("Authorization: Bearer {}\r\n", endpoint.token());
        let headers = format!("{auth}MCP-Protocol-Version: {MODERN}\r\nMcp-Method: tools/call\r\n");
        let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"list_sessions","_meta":{(VERSION_KEY):MODERN}}});
        for h in [
            &auth,
            &headers,
            &format!("{headers}Mcp-Name: send_input\r\n"),
        ] {
            let (status, text) = request(&endpoint, "POST", h, call.clone());
            assert_eq!(status, 400);
            assert_eq!(
                serde_json::from_str::<Value>(&text).unwrap()["error"]["code"],
                -32020
            );
        }
        assert!(rx.try_recv().is_err());
        let worker = std::thread::spawn(move || {
            let req = rx.blocking_recv().unwrap();
            assert!(matches!(req.tool, Tool::ListSessions {}));
            assert!(!req.finished.is_cancelled());
            req.reply.send(Ok(json!({"sessions":[]}))).unwrap();
            req.finished
        });
        let (status, text) = request(
            &endpoint,
            "POST",
            &format!("{headers}Mcp-Name: list_sessions\r\n"),
            call,
        );
        assert_eq!(status, 200);
        let res: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(res["result"]["structuredContent"], json!({"sessions":[]}));
        assert_eq!(res["result"]["resultType"], "complete");
        server::assert_finished(worker.join().unwrap());
        drop(endpoint);
    }
}
