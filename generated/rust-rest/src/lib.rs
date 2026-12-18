#![allow(rustdoc::invalid_rust_codeblocks)]
#![allow(unreachable_code)]
#![allow(unused_results)]
#[allow(unused_imports)]
pub use progenitor_client::{ByteStream, ClientInfo, Error, ResponseValue};
#[allow(unused_imports)]
use progenitor_client::{ClientHooks, OperationInfo, RequestBuilderExt, encode_path};
/// Types used as operation parameters and responses.
#[allow(clippy::all)]
pub mod types {
    /**How the answering server was built.

    Returned by `GET /info`, so an operator can tell which release, toolchain and feature set a hub is running.*/
    #[derive(::serde::Deserialize, ::serde::Serialize, Clone, Debug)]
    pub struct BuildInfo {
        ///The crate features it was built with, which name the services it can mount.
        pub features: ::std::vec::Vec<::std::string::String>,
        ///The crate the server was built from.
        pub name: ::std::string::String,
        ///The cargo profile, `debug` or `release`.
        pub profile: ::std::string::String,
        ///The `rustc --version` that compiled it.
        pub rustc: ::std::string::String,
        ///The target triple it was compiled for.
        pub target: ::std::string::String,
        ///Its version.
        pub version: ::std::string::String,
    }
    ///An agent the hub has evicted, and the address now refused because of it.
    #[derive(::serde::Deserialize, ::serde::Serialize, Clone, Debug)]
    pub struct EvictedAgent {
        pub agent_id: ::std::string::String,
        pub blocked_ip: ::std::string::String,
    }
    ///ASCII letters, digits, `.`, `_`, `-`, `+` and `@`; not `.`, `..` or a reserved Windows name.
    #[derive(::serde::Serialize, Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
    #[serde(transparent)]
    pub struct Filename(::std::string::String);
    impl ::std::ops::Deref for Filename {
        type Target = ::std::string::String;
        fn deref(&self) -> &::std::string::String {
            &self.0
        }
    }
    impl ::std::convert::From<Filename> for ::std::string::String {
        fn from(value: Filename) -> Self {
            value.0
        }
    }
    impl ::std::str::FromStr for Filename {
        type Err = self::error::ConversionError;
        fn from_str(value: &str) -> ::std::result::Result<Self, self::error::ConversionError> {
            if value.chars().count() > 255usize {
                return Err("longer than 255 characters".into());
            }
            static PATTERN: ::std::sync::LazyLock<::regress::Regex> =
                ::std::sync::LazyLock::new(|| ::regress::Regex::new("^[A-Za-z0-9._+@-]*[A-Za-z0-9_+@-]$").unwrap());
            // skipcq: RS-W1033 -- regress's `find` gives an `Option`, not an iterator
            if PATTERN.find(value).is_none() {
                return Err("doesn't match pattern \"^[A-Za-z0-9._+@-]*[A-Za-z0-9_+@-]$\"".into());
            }
            Ok(Self(value.to_string()))
        }
    }
    impl ::std::convert::TryFrom<&str> for Filename {
        type Error = self::error::ConversionError;
        fn try_from(value: &str) -> ::std::result::Result<Self, self::error::ConversionError> {
            value.parse()
        }
    }
    impl ::std::convert::TryFrom<::std::string::String> for Filename {
        type Error = self::error::ConversionError;
        fn try_from(value: ::std::string::String) -> ::std::result::Result<Self, self::error::ConversionError> {
            value.parse()
        }
    }
    impl<'de> ::serde::Deserialize<'de> for Filename {
        fn deserialize<D>(deserializer: D) -> ::std::result::Result<Self, D::Error>
        where
            D: ::serde::Deserializer<'de>,
        {
            ::std::string::String::deserialize(deserializer)?
                .parse()
                .map_err(|e: self::error::ConversionError| <D::Error as ::serde::de::Error>::custom(e.to_string()))
        }
    }
    /**Server liveness probe response.

    Returned by `GET /health`.*/
    #[derive(::serde::Deserialize, ::serde::Serialize, Clone, Debug)]
    pub struct HealthResponse {
        pub service: ::std::string::String,
        pub status: ::std::string::String,
    }
    /// Error types.
    pub mod error {
        /// Error from a `TryFrom` or `FromStr` implementation.
        pub struct ConversionError(::std::borrow::Cow<'static, str>);
        impl ::std::error::Error for ConversionError {}
        impl ::std::fmt::Display for ConversionError {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> Result<(), ::std::fmt::Error> {
                ::std::fmt::Display::fmt(&self.0, f)
            }
        }
        impl ::std::fmt::Debug for ConversionError {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> Result<(), ::std::fmt::Error> {
                ::std::fmt::Debug::fmt(&self.0, f)
            }
        }
        impl From<&'static str> for ConversionError {
            fn from(value: &'static str) -> Self {
                Self(value.into())
            }
        }
        impl From<String> for ConversionError {
            fn from(value: String) -> Self {
                Self(value.into())
            }
        }
    }
}
#[derive(Clone, Debug)]
/**Client for Edge Toolkit REST API

ws-server HTTP surface: health probe, build information, module discovery, module assets,
per-agent storage, and the admin routes that block client addresses and evict agents. The storage routes are an
anonymous S3-compatible interface, addressed path-style as /storage/{agent_id}/{filename} (bucket = agent_id,
key = filename), they answer PUT/GET/HEAD with an ETag, so a standard S3 client can read and write objects without
credentials. A client address the hub has blocked is refused by them with 403. The admin routes take the hub's
WS_ADMIN_TOKEN as a bearer token.

Version: 0.1.0*/
pub struct Client {
    pub(crate) baseurl: String,
    pub(crate) client: reqwest::Client,
}
impl Client {
    /// Create a new client.
    ///
    /// `baseurl` is the base URL provided to the internal
    /// `reqwest::Client`, and should include a scheme and hostname,
    /// as well as port and a path stem if applicable.
    pub fn new(baseurl: &str) -> Self {
        #[cfg(target_arch = "wasm32")]
        let baseurl_owned = if baseurl.is_empty() {
            ::web_sys::window()
                .and_then(|w| w.location().origin().ok())
                .unwrap_or_default()
        } else {
            baseurl.to_string()
        };
        #[cfg(target_arch = "wasm32")]
        let baseurl = baseurl_owned.as_str();
        #[cfg(not(target_arch = "wasm32"))]
        let client = {
            let dur = ::std::time::Duration::from_secs(15u64);
            reqwest::ClientBuilder::new().connect_timeout(dur).timeout(dur)
        };
        #[cfg(target_arch = "wasm32")]
        let client = reqwest::ClientBuilder::new();
        Self::new_with_client(baseurl, client.build().unwrap())
    }
    /// Construct a new client with an existing `reqwest::Client`,
    /// allowing more control over its configuration.
    ///
    /// `baseurl` is the base URL provided to the internal
    /// `reqwest::Client`, and should include a scheme and hostname,
    /// as well as port and a path stem if applicable.
    pub fn new_with_client(baseurl: &str, client: reqwest::Client) -> Self {
        Self {
            baseurl: baseurl.to_string(),
            client,
        }
    }
}
impl ClientInfo<()> for Client {
    fn api_version() -> &'static str {
        "0.1.0"
    }
    fn baseurl(&self) -> &str {
        self.baseurl.as_str()
    }
    fn client(&self) -> &reqwest::Client {
        &self.client
    }
    fn inner(&self) -> &() {
        &()
    }
}
#[cfg(not(target_arch = "wasm32"))]
mod retry;
impl ClientHooks<()> for &Client {
    #[cfg(not(target_arch = "wasm32"))]
    async fn exec(&self, request: ::reqwest::Request, _info: &OperationInfo) -> ::reqwest::Result<::reqwest::Response> {
        crate::retry::execute(self.client(), request).await
    }
}
#[allow(clippy::all)]
impl Client {
    /**Evict an agent: block the address it last connected from, and drop the messages it queued

    The block is the one [`block_ip`] makes, so it takes every agent on that address with it. The direct messages
    the agent sent that are still waiting for their recipients are dropped, so nothing it queued is delivered after
    it is gone.

    Sends a `DELETE` request to `/agents/{agent_id}`

    Arguments:
    - `agent_id`: Agent to evict
    */
    pub async fn evict_agent<'a>(&'a self, agent_id: &'a str) -> Result<ResponseValue<types::EvictedAgent>, Error<()>> {
        let url = format!("{}/agents/{}", self.baseurl, encode_path(&agent_id.to_string()),);
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self
            .client
            .delete(url)
            .header(
                ::reqwest::header::ACCEPT,
                ::reqwest::header::HeaderValue::from_static("application/json"),
            )
            .headers(header_map)
            .build()?;
        let info = OperationInfo {
            operation_id: "evict_agent",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => ResponseValue::from_response(response).await,
            401u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            403u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            503u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Block an address: refuse it on every hub of the backplane

    Every open socket from that address is closed within a heartbeat, whichever agent it carries, and every later
    connection from it is refused. The block outlives a hub restart: a local hub saves it with its registry, and a
    NATS-backed hub keeps it in the shared blocklist.

    Blocking an address already blocked succeeds again, so the request can be repeated safely. A path segment that
    is not an IPv4 or IPv6 address matches no route and is answered 404.

    Sends a `PUT` request to `/blocked-ips/{ip}`

    Arguments:
    - `ip`: IPv4 or IPv6 address to block
    */
    pub async fn block_ip<'a>(&'a self, ip: &'a str) -> Result<ResponseValue<()>, Error<()>> {
        let url = format!("{}/blocked-ips/{}", self.baseurl, encode_path(&ip.to_string()),);
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self.client.put(url).headers(header_map).build()?;
        let info = OperationInfo {
            operation_id: "block_ip",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            204u16 => Ok(ResponseValue::empty(response)),
            401u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            403u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            503u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Liveness probe

    Returns a small JSON document identifying the service so external
    monitors can confirm the server is reachable and serving requests.

    Sends a `GET` request to `/health`

    */
    pub async fn health<'a>(&'a self) -> Result<ResponseValue<types::HealthResponse>, Error<()>> {
        let url = format!("{}/health", self.baseurl,);
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self
            .client
            .get(url)
            .header(
                ::reqwest::header::ACCEPT,
                ::reqwest::header::HeaderValue::from_static("application/json"),
            )
            .headers(header_map)
            .build()?;
        let info = OperationInfo { operation_id: "health" };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => ResponseValue::from_response(response).await,
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Build information

    Returns the release, toolchain, target and features the server was built with.

    Sends a `GET` request to `/info`

    */
    pub async fn info<'a>(&'a self) -> Result<ResponseValue<types::BuildInfo>, Error<()>> {
        let url = format!("{}/info", self.baseurl,);
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self
            .client
            .get(url)
            .header(
                ::reqwest::header::ACCEPT,
                ::reqwest::header::HeaderValue::from_static("application/json"),
            )
            .headers(header_map)
            .build()?;
        let info = OperationInfo { operation_id: "info" };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => ResponseValue::from_response(response).await,
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**List the names of every module the server is currently serving

    Sends a `GET` request to `/modules/`

    */
    pub async fn list_modules_handler<'a>(
        &'a self,
    ) -> Result<ResponseValue<::std::vec::Vec<::std::string::String>>, Error<()>> {
        let url = format!("{}/modules/", self.baseurl,);
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self
            .client
            .get(url)
            .header(
                ::reqwest::header::ACCEPT,
                ::reqwest::header::HeaderValue::from_static("application/json"),
            )
            .headers(header_map)
            .build()?;
        let info = OperationInfo {
            operation_id: "list_modules_handler",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => ResponseValue::from_response(response).await,
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Fetch a file from a module's bundled static assets

    `path` is resolved relative to the module's bundle root; an unknown module or missing file returns 404.

    Both path parameters can themselves contain `/`. A module is served under the name its `package.json`
    declares, which carries an owner scope (`@scope/name`) for anything published to a registry, and `path`
    addresses sub-directories of the bundle. A client that percent-encodes each parameter as one path segment
    turns those slashes into `%2F` and asks for something no server serves, so build the request path rather
    than passing the values through a per-segment encoder.

    Sends a `GET` request to `/modules/{name}/{path}`

    Arguments:
    - `name`: Module name, as its package.json declares it -- may be scoped
    - `path`: Path of the file within the module bundle
    */
    pub async fn get_module_file<'a>(
        &'a self,
        name: &'a str,
        path: &'a str,
    ) -> Result<ResponseValue<ByteStream>, Error<()>> {
        let url = format!(
            "{}/modules/{}/{}",
            self.baseurl,
            encode_path(&name.to_string()),
            encode_path(&path.to_string()),
        );
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self.client.get(url).headers(header_map).build()?;
        let info = OperationInfo {
            operation_id: "get_module_file",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => Ok(ResponseValue::stream(response)),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Download a file previously written to the named agent's storage bucket

    Sends a `GET` request to `/storage/{agent_id}/{filename}`

    Arguments:
    - `agent_id`: Agent identifier
    - `filename`: Stored filename
    */
    pub async fn get_file<'a>(
        &'a self,
        agent_id: &'a str,
        filename: &'a types::Filename,
    ) -> Result<ResponseValue<ByteStream>, Error<()>> {
        let url = format!(
            "{}/storage/{}/{}",
            self.baseurl,
            encode_path(&agent_id.to_string()),
            encode_path(&filename.to_string()),
        );
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self.client.get(url).headers(header_map).build()?;
        let info = OperationInfo {
            operation_id: "get_file",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => Ok(ResponseValue::stream(response)),
            400u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            403u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Upload a file to an agent's storage bucket

    Only the agent that owns the bucket may write to it: the agent must be connected, and the request must come from
    the address it is connected from. The path component must be a single filename, not a nested path.

    Sends a `PUT` request to `/storage/{agent_id}/{filename}`

    Arguments:
    - `agent_id`: Agent identifier (must be a connected agent)
    - `filename`: Filename to write
    - `body`: Raw file bytes
    */
    pub async fn put_file<'a, B: Into<reqwest::Body>>(
        &'a self,
        agent_id: &'a str,
        filename: &'a types::Filename,
        body: B,
    ) -> Result<ResponseValue<()>, Error<()>> {
        let url = format!(
            "{}/storage/{}/{}",
            self.baseurl,
            encode_path(&agent_id.to_string()),
            encode_path(&filename.to_string()),
        );
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self
            .client
            .put(url)
            .header(
                ::reqwest::header::CONTENT_TYPE,
                ::reqwest::header::HeaderValue::from_static("application/octet-stream"),
            )
            .body(body)
            .headers(header_map)
            .build()?;
        let info = OperationInfo {
            operation_id: "put_file",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => Ok(ResponseValue::empty(response)),
            400u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            403u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
    /**Return a stored object's metadata without its body (S3 `HeadObject`)

    Same addressing and 404 handling as [`get_file`], but the response carries headers only: the object's `ETag`
    and its size as `Content-Length`. S3 clients issue `HEAD` to stat an object (existence, size, entity tag)
    before downloading, so it reports the same `ETag` a `GET` would.

    Sends a `HEAD` request to `/storage/{agent_id}/{filename}`

    Arguments:
    - `agent_id`: Agent identifier
    - `filename`: Stored filename
    */
    pub async fn head_file<'a>(
        &'a self,
        agent_id: &'a str,
        filename: &'a types::Filename,
    ) -> Result<ResponseValue<()>, Error<()>> {
        let url = format!(
            "{}/storage/{}/{}",
            self.baseurl,
            encode_path(&agent_id.to_string()),
            encode_path(&filename.to_string()),
        );
        let mut header_map = ::reqwest::header::HeaderMap::with_capacity(1usize);
        header_map.append(
            ::reqwest::header::HeaderName::from_static("api-version"),
            ::reqwest::header::HeaderValue::from_static(Self::api_version()),
        );
        #[allow(unused_mut)]
        let mut request = self.client.head(url).headers(header_map).build()?;
        let info = OperationInfo {
            operation_id: "head_file",
        };
        match (|request: &mut ::reqwest::Request| {
            #[cfg(feature = "tracing")]
            {
                let cx = <::tracing::Span as ::tracing_opentelemetry::OpenTelemetrySpanExt>::context(
                    &::tracing::Span::current(),
                );
                ::opentelemetry::global::get_text_map_propagator(|propagator| {
                    propagator.inject_context(&cx, &mut ::opentelemetry_http::HeaderInjector(request.headers_mut()));
                });
            }
            #[cfg(not(feature = "tracing"))]
            let _ = request;
            async { Ok::<(), ::std::convert::Infallible>(()) }
        })(&mut request)
        .await
        {
            Ok(_) => {}
            Err(e) => return Err(Error::Custom(e.to_string())),
        }
        self.pre(&mut request, &info).await?;
        let result = self.exec(request, &info).await;
        self.post(&result, &info).await?;
        let response = result?;
        match response.status().as_u16() {
            200u16 => Ok(ResponseValue::empty(response)),
            400u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            403u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            404u16 => Err(Error::ErrorResponse(ResponseValue::empty(response))),
            _ => Err(Error::UnexpectedResponse(response)),
        }
    }
}
/// Items consumers will typically use such as the Client.
pub mod prelude {
    #[allow(unused_imports)]
    pub use super::Client;
}

#[cfg(feature = "mock")]
pub mod mock;
