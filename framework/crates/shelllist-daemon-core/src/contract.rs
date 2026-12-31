//! Executable wire contracts. Rust DTOs describe structure; policy stays explicit.
use schemars::{JsonSchema, generate::SchemaSettings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One coordinated product cutover, not a negotiated range of supported versions.
pub const CONTRACT_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionMode {
    Read,
    Effect,
    Operation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Sensitivity {
    Public,
    SensitiveRead,
    Effect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MethodPolicy {
    pub execution: ExecutionMode,
    pub sensitivity: Sensitivity,
    pub conflict_domain: &'static str,
    pub ack_budget_ms: u32,
    pub request_bytes: usize,
    pub result_bytes: usize,
    /// Concurrent handlers of this method, including effects with abandoned waits.
    pub max_in_flight: usize,
    /// Concurrent policy-governed handlers across methods for one bus owner.
    pub max_owner_in_flight: usize,
}

impl MethodPolicy {
    #[must_use]
    pub const fn new(
        execution: ExecutionMode,
        sensitivity: Sensitivity,
        conflict_domain: &'static str,
    ) -> Self {
        Self {
            execution,
            sensitivity,
            conflict_domain,
            ack_budget_ms: 30_000,
            request_bytes: 1024 * 1024,
            result_bytes: 16 * 1024 * 1024,
            max_in_flight: 16,
            max_owner_in_flight: 8,
        }
    }
}

/// Input and output schemas differ deliberately: Serde defaults permit omitted
/// request fields, but fields always emitted by a reply remain required.
#[must_use]
pub fn method_schemas<P: JsonSchema, R: JsonSchema>() -> Value {
    json!({
        "params_schema": SchemaSettings::draft2020_12().for_deserialize().into_generator().into_root_schema_for::<P>(),
        "result_schema": SchemaSettings::draft2020_12().for_serialize().into_generator().into_root_schema_for::<R>(),
    })
}

/// One method as types, for whoever calls it: its name on the wire, what it takes,
/// what it gives, and the field of the reply's `data` that holds it. An empty
/// name means that the result is the whole of `data`.
pub trait Call {
    const NAME: &'static str;
    const RESPONSE_KEY: &'static str;
    type Params;
    type Result;
}

/// Why a call could not be read. The daemon answers with its own error code.
#[derive(Debug)]
pub enum CallError {
    UnknownMethod,
    Params(serde_json::Error),
}

/// The table of methods that both macros below declare. Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! declare_method_table {
    ($($variant:ident {
        name: $name:literal, params: $params:ty, result: $result:ty,
        response_key: $key:literal, $(policy: $policy:expr,)? $(stream: $stream:expr,)?
        example: $example:expr, $(pagination: $pagination:expr,)? $(registry: $registry:expr,)?
    })+) => {
        pub const METHODS: &[&str] = &[$($name),+];
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Method { $($variant),+ }
        impl Method {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            #[deny(unreachable_patterns)]
            pub fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$variant),)+ _ => None }
            }
            pub const fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
            pub const fn response_key(self) -> &'static str {
                match self { $(Self::$variant => $key),+ }
            }
            /// `None`: the daemon sets no deadline and no limits for this method.
            pub const fn policy(self) -> Option<$crate::MethodPolicy> {
                match self { $(Self::$variant => $crate::declared!($($policy)?)),+ }
            }
            /// The stream that tells when the result of this method changed.
            pub const fn stream(self) -> Option<&'static str> {
                match self { $(Self::$variant => $crate::declared!($($stream)?)),+ }
            }
            /// Parameters that the daemon can read.
            pub fn example(self) -> serde_json::Value {
                match self { $(Self::$variant => {
                    let params: $params = $example;
                    serde_json::json!(params)
                }),+ }
            }
            pub fn registry_entry(self) -> serde_json::Value {
                let mut entry = match self { $(Self::$variant => $crate::method_registry_entry!(
                    self, $params, $result, [$($registry)?] [$($pagination)?]
                )),+ };
                entry["name"] = serde_json::json!(self.name());
                entry
            }
        }
    };
}

/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! declared {
    () => {
        None
    };
    ($value:expr) => {
        Some($value)
    };
}

/// The published entry of a method: as written by hand, or made from its types.
/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! method_registry_entry {
    ($method:expr, $params:ty, $result:ty, [$registry:expr] []) => {
        $registry
    };
    ($method:expr, $params:ty, $result:ty, [] [$($pagination:expr)?]) => {{
        let mut entry = $crate::method_schemas::<$params, $result>();
        entry["response_key"] = serde_json::json!($method.response_key());
        entry["params_example"] = $method.example();
        if let Some(stream) = $method.stream() {
            entry["stream"] = serde_json::json!(stream);
        }
        if let Some(policy) = $method.policy() {
            entry["policy"] = serde_json::json!(policy);
        }
        $(entry["pagination"] = $pagination;)?
        entry
    }};
}

/// Declares the methods of a daemon in its `api` crate: names, types, policies,
/// examples and the registry. The daemon implements the `Handler` trait this makes,
/// one function for each method, so a method without a handler or with other types
/// does not compile. A caller uses the unit struct of a method through [`Call`].
///
/// A handler also gets the identity of the connection that asks, given by the
/// server and never read from the message.
///
/// `policy`, `stream` and `pagination` can be left out. `registry` is for a protocol
/// whose contract was published by hand before it had types: the entry as it is, without
/// its name. The types then need no schemas.
#[macro_export]
macro_rules! declare_api {
    (
        reply: $reply:ty;
        $($variant:ident {
            name: $name:literal,
            params: $params:ty,
            result: $result:ty,
            handler: $handler:ident,
            reply: $build:expr,
            response_key: $key:literal,
            $(policy: $policy:expr,)?
            $(stream: $stream:expr,)?
            example: $example:expr,
            $(pagination: $pagination:expr,)?
            $(registry: $registry:expr,)?
        })+
    ) => {
        $crate::declare_method_table! { $($variant {
            name: $name, params: $params, result: $result, response_key: $key,
            $(policy: $policy,)? $(stream: $stream,)? example: $example,
            $(pagination: $pagination,)? $(registry: $registry,)?
        })+ }
        /// A call that was read: the method and its parameters.
        #[derive(Debug)]
        pub enum Request { $($variant($params)),+ }
        impl Request {
            pub fn decode(name: &str, params: serde_json::Value) -> Result<Self, $crate::CallError> {
                match Method::parse(name).ok_or($crate::CallError::UnknownMethod)? {
                    $(Method::$variant => serde_json::from_value(params)
                        .map(Self::$variant)
                        .map_err($crate::CallError::Params)),+
                }
            }
            pub async fn dispatch<H: Handler>(
                self,
                handler: &H,
                owner: Option<String>,
            ) -> Result<$reply, H::Error> {
                match self {
                    $(Self::$variant(params) => handler.$handler(params, owner).await.map($variant::reply)),+
                }
            }
        }
        /// What the daemon does for each method.
        pub trait Handler: Sync {
            type Error;
            $(fn $handler(
                &self,
                params: $params,
                owner: Option<String>,
            ) -> impl ::core::future::Future<Output = Result<$result, Self::Error>> + Send;)+
        }
        $(#[derive(Debug, Clone, Copy)]
        pub struct $variant;
        impl $variant {
            pub fn reply(value: $result) -> $reply { ($build)(value) }
        }
        impl $crate::Call for $variant {
            const NAME: &'static str = $name;
            const RESPONSE_KEY: &'static str = $key;
            type Params = $params;
            type Result = $result;
        })+
    };
}

/// One declaration links wire name, live parameter/result types, policy, handler,
/// registry and fixture reply constructor. Domain errors and validation stay local.
///
/// For a daemon without an `api` crate; the others use [`declare_api`].
#[macro_export]
macro_rules! declare_methods {
    (
        api: $api:ty, error: $error:ty, reply: $reply:ty,
        decode: $decode:path, unsupported: $unsupported:expr;
        $($variant:ident {
            name: $name:literal,
            params: $params:ty,
            result: $result:ty,
            handler: $handler:ident,
            reply: $build:expr,
            response_key: $key:literal,
            policy: $policy:expr,
            stream: $stream:expr,
            example: $example:expr,
            $(pagination: $pagination:expr,)?
        })+
    ) => {
        $crate::declare_method_table! { $($variant {
            name: $name, params: $params, result: $result, response_key: $key,
            policy: $policy, stream: $stream, example: $example,
            $(pagination: $pagination,)?
        })+ }
        pub(crate) enum Request { $($variant($params)),+ }
        impl Request {
            pub(crate) fn decode(name: &str, params: serde_json::Value) -> Result<Self, $error> {
                let method = Method::parse(name).ok_or_else(|| ($unsupported)(name))?;
                match method { $(Method::$variant => $decode(params).map(Self::$variant)),+ }
            }
            pub(crate) async fn dispatch(self, api: &$api, owner: Option<String>) -> Result<$reply, $error> {
                match self { $(Self::$variant(params) => {
                    let result: Result<$result, $error> = api.$handler(params, owner).await;
                    result.map($variant::reply)
                }),+ }
            }
        }
        $(pub(crate) struct $variant;
        impl $variant {
            pub(crate) fn reply(value: $result) -> $reply { ($build)(value) }
        })+
    };
}

#[cfg(test)]
mod tests {
    use super::{CallError, ExecutionMode, MethodPolicy, Sensitivity, method_schemas};
    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    #[derive(Default, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    pub(crate) struct Params {
        #[serde(default)]
        count: u32,
    }
    pub(crate) struct Api;
    impl Api {
        async fn count(&self, params: Params, _owner: Option<String>) -> Result<u32, String> {
            Ok(params.count)
        }
    }
    fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
        serde_json::from_value(value).map_err(|error| error.to_string())
    }
    declare_methods! {
        api: Api, error: String, reply: Value,
        decode: decode, unsupported: |name| format!("Unsupported method: {name}");
        Count {
            name: "test.count",
            params: Params,
            result: u32,
            handler: count,
            reply: |count| json!({"count": count}),
            response_key: "count",
            policy: MethodPolicy::new(ExecutionMode::Read, Sensitivity::Public, "test"),
            stream: "test.changed",
            example: Params { count: 1 },
        }
    }
    #[test]
    fn declaration_drives_decode_handler_reply_and_registry() {
        use std::{
            future::Future,
            task::{Context, Poll, Waker},
        };
        assert_eq!(METHODS, &["test.count"]);
        assert!(crate::validate_unique_names(METHODS).is_ok());
        assert!(crate::validate_unique_names(&[METHODS[0], METHODS[0]]).is_err());
        assert_eq!(Method::ALL[0].name(), METHODS[0]);
        assert_eq!(Method::Count.response_key(), "count");
        let entry = Method::Count.registry_entry();
        assert_eq!(entry["params_schema"]["additionalProperties"], false);
        assert_eq!(entry["result_schema"]["type"], "integer");
        let schemas = method_schemas::<Params, Params>();
        assert!(schemas["params_schema"].get("required").is_none());
        assert_eq!(schemas["result_schema"]["required"], json!(["count"]));
        assert!(Request::decode("missing", json!({})).is_err());
        assert!(Request::decode("test.count", json!({"count":"wrong"})).is_err());
        let request = Request::decode("test.count", json!({"count":4})).unwrap();
        let mut future = std::pin::pin!(request.dispatch(&Api, None));
        assert_eq!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(json!({"count":4})))
        );
    }

    /// What a protocol needs that had a contract before it had types.
    mod by_hand {
        use super::{CallError, json};
        use crate::{ApiIdentity, Call, read_result};
        use serde_json::Value;
        const API: ApiIdentity = ApiIdentity::new("test", 1);
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        pub struct Moved {
            from: u32,
            to: u32,
        }
        declare_api! {
            reply: Value;
            Move {
                name: "test.move", params: u32, result: Moved, handler: go,
                reply: |moved| json!(moved), response_key: "", stream: "test.changed", example: 4,
                registry: json!({"params": "a number", "result": "from,to"}),
            }
        }
        struct Daemon;
        impl Handler for Daemon {
            type Error = String;
            async fn go(&self, to: u32, _: Option<String>) -> Result<Moved, String> {
                Ok(Moved { from: 1, to })
            }
        }
        #[test]
        fn a_method_without_policy_or_schemas_whose_result_is_the_whole_body() {
            assert_eq!(METHODS, &[Method::ALL[0].name()]);
            assert_eq!(Method::Move.response_key(), "");
            assert_eq!(Method::Move.policy(), None);
            assert_eq!(Method::Move.stream(), Some("test.changed"));
            assert_eq!(Method::Move.example(), 4);
            let entry = json!({"name": "test.move", "params": "a number", "result": "from,to"});
            assert_eq!(Method::Move.registry_entry(), entry);
            let Err(CallError::Params(error)) = Request::decode(Move::NAME, json!("x")) else {
                panic!("a text is no number");
            };
            assert_eq!(
                error.to_string(),
                "invalid type: string \"x\", expected u32"
            );
            let request = Request::decode(Move::NAME, json!(4)).unwrap();
            let call = std::pin::pin!(request.dispatch(&Daemon, None));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            let std::task::Poll::Ready(Ok(body)) = Future::poll(call, &mut context) else {
                panic!("nothing to wait for");
            };
            let reply = crate::success(API, body).to_string();
            let moved = read_result::<Move>(API, &reply).unwrap();
            assert_eq!(moved, Moved { from: 1, to: 4 });
        }
    }
}
