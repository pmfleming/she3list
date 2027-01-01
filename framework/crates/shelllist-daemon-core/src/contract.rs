//! Executable wire contracts. Rust DTOs describe structure; policy stays explicit.
use schemars::{JsonSchema, generate::SchemaSettings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ApiIdentity;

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
/// what it gives, and the field of the reply's `data` that holds it.
pub trait Call {
    const NAME: &'static str;
    /// Empty when the reply has no such field. Then `WHOLE_BODY` is true.
    const RESPONSE_KEY: &'static str;
    /// `Result` is all of `data`, not only that field: the reply says more beside it, or
    /// has no such field.
    const WHOLE_BODY: bool = false;
    type Params;
    type Result;
}

/// A daemon as a type, for connections that know whom they lead to. Its `api` crate has
/// one unit struct for each socket, such as `clip_api::ClipDaemon`.
pub trait Target: std::fmt::Debug + Copy + Send + Sync + 'static {
    const API: ApiIdentity;
    /// It listens at `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
    const SOCKET: &'static str;
}

/// A method that the daemon `T` answers. [`declare_api`](crate::declare_api) says this of
/// each method for the daemons that it names.
#[diagnostic::on_unimplemented(
    message = "`{T}` does not answer the method `{Self}`",
    label = "a method of another daemon"
)]
pub trait CallTo<T: Target>: Call {}

/// Why a call could not be read. The daemon answers with its own error code.
#[derive(Debug)]
pub enum CallError {
    UnknownMethod,
    Params(serde_json::Error),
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

/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! response_key {
    () => {
        ""
    };
    ($key:literal) => {
        $key
    };
}

/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! answered_by {
    ($method:ident, [$($daemon:ty),+ $(,)?]) => {
        $(impl $crate::CallTo<$daemon> for $method {})+
    };
    // `target_sockets` says what is wrong, once for all methods.
    ($method:ident, $other:tt) => {};
}

/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! target_sockets {
    ([$($daemon:ty),+ $(,)?]) => {
        &[$(<$daemon as $crate::Target>::SOCKET),+]
    };
    ($other:tt) => {
        compile_error!("`daemons` is a list with at least one daemon, such as `[crate::ClipDaemon]`")
    };
}

/// The published entry of a method: as written by hand, or made from its types.
/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! method_registry_entry {
    ($method:expr, $params:ty, $result:ty, [$registry:expr] []) => {{
        let entry: serde_json::Value = $registry;
        assert!(
            entry.is_object(),
            "the `registry` of `{}` is not a JSON object",
            $method.name()
        );
        entry
    }};
    ($method:expr, $params:ty, $result:ty, [$registry:expr] [$pagination:expr]) => {
        compile_error!("`registry` is the whole entry: write `pagination` into it")
    };
    ($method:expr, $params:ty, $result:ty, [] [$($pagination:expr)?]) => {{
        let mut entry = $crate::method_schemas::<$params, $result>();
        if !$method.response_key().is_empty() {
            entry["response_key"] = serde_json::json!($method.response_key());
        }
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
/// `daemons` names who answers these methods, as types ([`Target`](crate::Target)). A
/// connection to another daemon does not take them: that does not compile. There is more
/// than one only where several daemons share a protocol and all answer the same method.
///
/// A handler also gets the identity of the connection that asks, given by the
/// server and never read from the message.
///
/// `whole_body: true` after `response_key` is for a reply with more than one field:
/// `result` is then the type of the whole body, see [`Call::WHOLE_BODY`]. Only with it can
/// `response_key` be left out, for a reply that has no such field.
///
/// `params_optional: true` is for a protocol whose callers may send an empty text instead of
/// parameters: [`Request::decode_text`] reads it as `{}`.
///
/// With `on: socket;` at its head the declaration is for the binary socket, and nothing in it
/// is JSON. [`api`](crate::api) says what it makes:
///
/// ```
/// use shelllist_daemon_core::{api::Daemon, declare_api, socket::{Fingerprint, ApiName, Opening}};
///
/// #[derive(Debug, Clone, Copy)]
/// pub struct LampDaemon;
/// impl Daemon for LampDaemon {
///     // In an api crate this is `crate::OPENING`, see `on_socket!`.
///     const OPENING: Opening = Opening {
///         name: ApiName::new("lamp-api"),
///         fingerprint: Fingerprint::from_bytes([0; 32]),
///     };
///     const SOCKET: &'static str = "lamp-daemon";
/// }
/// #[derive(serde::Serialize, serde::Deserialize)]
/// pub enum NotSwitched { NoLamp, TooHot { degrees: u8 } }
///
/// declare_api! {
///     on: socket;
///     daemons: [LampDaemon];
///     table: 0;
///     methods {
///         /// Turns the lamp on or off.
///         Switch {
///             name: "lamp.switch", params: bool, result: (), refuses: NotSwitched,
///             handler: switch, example: true,
///         }
///     }
///     streams {
///         Brightness {
///             name: "lamp.brightness", state: u8, handler: brightness, example: 80,
///         }
///     }
/// }
/// # fn main() {}
/// ```
///
/// Of a method, `refuses`, `then` (the stream that goes on after the answer), `policy` and
/// `result_example` can be left out, in this order; of a stream `part` with `part_example`,
/// `refuses` and `policy`; its `handler` stands between these two. What follows is about the
/// form for lines of JSON.
///
/// `policy`, `stream` and `pagination` can be left out. `registry` is for a protocol
/// whose contract was published by hand before it had types: the entry as it is, without
/// its name. The types then need no schemas.
///
/// `reply: Reply, published: form;` is for a contract whose entries have another form. Every
/// entry goes through that function, `fn(Method, Value) -> Value`.
///
/// ```
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: [Daemon];
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), whole_body: true, example: 2,
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
///
/// `whole_body: true` is the only way to say that a reply has no field of its own. An
/// empty `response_key` does not compile, with or without it:
///
/// ```compile_fail,E0080
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: [Daemon];
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), response_key: "", whole_body: true, example: 2,
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
#[macro_export]
macro_rules! declare_api {
    (on: socket; $($table:tt)*) => {
        $crate::declare_socket_api! { $($table)* }
    };
    (
        daemons: $daemons:tt;
        reply: $reply:ty $(, published: $published:expr)?;
        $($variant:ident {
            name: $name:literal,
            params: $params:ty,
            $(params_optional: $optional:literal,)?
            result: $result:ty,
            handler: $handler:ident,
            reply: $build:expr,
            $(response_key: $key:literal,)?
            $(whole_body: $whole:literal,)?
            $(policy: $policy:expr,)?
            $(stream: $stream:expr,)?
            example: $example:expr,
            $(pagination: $pagination:expr,)?
            $(registry: $registry:expr,)?
        })+
    ) => {
        pub const METHODS: &[&str] = &[$($name),+];
        /// The [`Target::SOCKET`]($crate::Target::SOCKET) of each daemon that answers these.
        pub const SOCKETS: &[&str] = $crate::target_sockets!($daemons);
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
                match self { $(Self::$variant => $crate::response_key!($($key)?)),+ }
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
            /// The published entry, with sorted keys.
            pub fn registry_entry(self) -> serde_json::Value {
                let mut entry = match self { $(Self::$variant => $crate::method_registry_entry!(
                    self, $params, $result, [$($registry)?] [$($pagination)?]
                )),+ };
                entry["name"] = serde_json::json!(self.name());
                $(let mut entry = ($published)(self, entry);)?
                entry.sort_all_objects();
                entry
            }
        }
        /// A call that was read: the method and its parameters.
        pub enum Request { $($variant($params)),+ }
        /// Names the method only: parameters may carry a secret, and then have no `Debug`.
        impl ::core::fmt::Debug for Request {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(match self { $(Self::$variant(_) => concat!(stringify!($variant), "(..)")),+ })
            }
        }
        impl Request {
            pub fn decode(name: &str, params: serde_json::Value) -> Result<Self, $crate::CallError> {
                match Method::parse(name).ok_or($crate::CallError::UnknownMethod)? {
                    $(Method::$variant => serde_json::from_value(params)
                        .map(Self::$variant)
                        .map_err($crate::CallError::Params)),+
                }
            }
            /// Reads the parameters from their text, for a protocol that tells its callers
            /// where in it the mistake is: the error has the line and the column.
            pub fn decode_text(name: &str, params: &str) -> Result<Self, $crate::CallError> {
                match Method::parse(name).ok_or($crate::CallError::UnknownMethod)? {
                    $(Method::$variant => {
                        let optional = false $(|| $optional)?;
                        let params = if optional && params.is_empty() { "{}" } else { params };
                        serde_json::from_str(params)
                            .map(Self::$variant)
                            .map_err($crate::CallError::Params)
                    })+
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
            const RESPONSE_KEY: &'static str = $crate::response_key!($($key)?);
            $(const WHOLE_BODY: bool = $whole;)?
            type Params = $params;
            type Result = $result;
        }
        $(const _: () = assert!(
            !$key.is_empty(),
            "leave `response_key` out when the reply has no such field, and say `whole_body: true`",
        );)?
        const _: () = assert!(
            <$variant as $crate::Call>::WHOLE_BODY
                || !<$variant as $crate::Call>::RESPONSE_KEY.is_empty(),
            "a method without `response_key` needs `whole_body: true`",
        );
        $crate::answered_by!($variant, $daemons);)+
    };
    // A daemon with a path, and without the brackets.
    (daemons: $(::)? $($path:ident)::+; $($rest:tt)*) => {
        const _: &[&str] = $crate::target_sockets!(($($path)::+));
    };
}

/// Mistakes in a table that get a message of their own. Each differs in one place from the
/// example of [`declare_api`], which compiles. The tests do not see which message it is.
///
/// No daemon:
///
/// ```compile_fail
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: [];
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), whole_body: true, example: 2,
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
///
/// No list, with and without a path:
///
/// ```compile_fail
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: Daemon;
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), whole_body: true, example: 2,
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
///
/// ```compile_fail
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: crate::Daemon;
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), whole_body: true, example: 2,
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
///
/// A part of the entry beside the whole entry:
///
/// ```compile_fail
/// # use shelllist_daemon_core::{ApiIdentity, Target, declare_api};
/// # #[derive(Debug, Clone, Copy)]
/// # pub struct Daemon;
/// # impl Target for Daemon {
/// #     const API: ApiIdentity = ApiIdentity::new("test-api", 1);
/// #     const SOCKET: &'static str = "test-daemon";
/// # }
/// # fn main() {}
/// declare_api! {
///     daemons: [Daemon];
///     reply: serde_json::Value;
///     Double {
///         name: "number.double", params: u32, result: u32, handler: double,
///         reply: |n| serde_json::json!(n), whole_body: true, example: 2,
///         pagination: serde_json::json!({}),
///         registry: serde_json::json!({"params": "a number"}),
///     }
/// }
/// ```
#[cfg(doctest)]
mod mistakes {}

#[cfg(test)]
mod tests {
    use super::{CallError, ExecutionMode, MethodPolicy, Sensitivity, method_schemas};
    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};

    use crate::{ApiIdentity, Target};
    #[derive(Debug, Clone, Copy)]
    pub struct TestDaemon;
    impl Target for TestDaemon {
        const API: ApiIdentity = ApiIdentity::new("test", 1);
        const SOCKET: &'static str = "test-daemon";
    }
    #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    pub struct Params {
        #[serde(default)]
        count: u32,
    }
    struct Api;
    impl Handler for Api {
        type Error = String;
        async fn count(&self, params: Params, _: Option<String>) -> Result<u32, String> {
            Ok(params.count)
        }
    }
    declare_api! {
        daemons: [TestDaemon];
        reply: Value;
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
        assert_eq!(SOCKETS, &["test-daemon"]);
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
        assert!(Request::decode_text("test.count", "4").is_err());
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
        use super::{CallError, TestDaemon, json};
        use crate::{Call, Target, read_result};
        use serde_json::Value;
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        pub struct Moved {
            from: u32,
            to: u32,
        }
        declare_api! {
            daemons: [TestDaemon];
            reply: Value;
            Move {
                name: "test.move", params: u32, result: Moved, handler: go,
                reply: |moved| json!(moved), whole_body: true, stream: "test.changed", example: 4,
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
            assert_eq!(SOCKETS, &[TestDaemon::SOCKET]);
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
            let request = Request::decode_text(Move::NAME, "4").unwrap();
            assert_eq!(format!("{request:?}"), "Move(..)");
            let call = std::pin::pin!(request.dispatch(&Daemon, None));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            let std::task::Poll::Ready(Ok(body)) = Future::poll(call, &mut context) else {
                panic!("nothing to wait for");
            };
            let reply = crate::success(TestDaemon::API, body).to_string();
            let moved = read_result::<Move>(TestDaemon::API, &reply).unwrap();
            assert_eq!(moved, Moved { from: 1, to: 4 });
        }
    }

    /// Parameters that carry a secret can do without `Debug`, and a request does not
    /// show them.
    #[allow(
        dead_code,
        reason = "a daemon uses all that is declared, this test a part"
    )]
    mod secret {
        use super::{TestDaemon, json};
        use serde_json::Value;
        #[derive(serde::Serialize, serde::Deserialize)]
        pub struct Passphrase {
            passphrase: String,
        }
        declare_api! {
            daemons: [TestDaemon];
            reply: Value;
            Unlock {
                name: "test.unlock", params: Passphrase, result: usize, handler: unlock,
                reply: |length| json!(length), whole_body: true,
                example: Passphrase { passphrase: "synthetic".into() },
                registry: json!({}),
            }
        }
        #[test]
        fn the_debug_text_of_a_request_has_no_parameters() {
            let request = Request::decode("test.unlock", Method::Unlock.example()).unwrap();
            assert_eq!(format!("{request:?}"), "Unlock(..)");
        }
    }

    /// Calls whose parameters are read from their text.
    #[allow(
        dead_code,
        reason = "a daemon uses all that is declared, this test a part"
    )]
    mod text {
        use super::{CallError, Params, TestDaemon, json};
        use serde_json::Value;
        declare_api! {
            daemons: [TestDaemon];
            reply: Value;
            Count {
                name: "test.count", params: Params, params_optional: true, result: u32,
                handler: count, reply: |count| json!(count), whole_body: true,
                example: Params { count: 1 },
            }
            Add {
                name: "test.add", params: Params, result: u32, handler: add,
                reply: |count| json!(count), whole_body: true, example: Params { count: 1 },
            }
        }
        fn refusal(name: &str, params: &str) -> String {
            match Request::decode_text(name, params) {
                Err(CallError::Params(error)) => error.to_string(),
                other => panic!("{other:?}"),
            }
        }
        #[test]
        fn a_mistake_in_the_text_is_told_with_its_place() {
            let wrong = "invalid type: string \"x\", expected u32 at line 2 column 13";
            assert_eq!(refusal("test.count", "{\n  \"count\":\"x\"}"), wrong);
            let empty = "EOF while parsing a value at line 1 column 0";
            assert_eq!(refusal("test.add", ""), empty);
            assert!(matches!(
                Request::decode_text("test.missing", "{}"),
                Err(CallError::UnknownMethod)
            ));
        }
        #[test]
        fn only_a_method_that_says_so_takes_an_empty_text() {
            let Ok(request) = Request::decode_text("test.count", "") else {
                panic!("its parameters can be left out");
            };
            let Request::Count(Params { count: 0 }) = &request else {
                panic!("nothing was said: {request:?}");
            };
        }
    }

    /// What the types say of a reply without a field of its own, and lists of daemons.
    #[allow(dead_code)] // Only the entries of these methods are looked at.
    mod whole_body {
        use super::{ApiIdentity, Target, TestDaemon, json};
        use serde_json::Value;
        #[derive(Debug, Clone, Copy)]
        pub struct OtherDaemon;
        impl Target for OtherDaemon {
            const API: ApiIdentity = TestDaemon::API;
            const SOCKET: &'static str = "other-daemon";
        }
        declare_api! {
            daemons: [TestDaemon, OtherDaemon,];
            reply: Value;
            Generated {
                name: "test.generated", params: u32, result: u32, handler: generated,
                reply: |n| json!(n), whole_body: true, example: 1,
            }
            Text {
                name: "test.text", params: u32, result: u32, handler: text,
                reply: |n| json!(n), whole_body: true, example: 1, registry: json!("params"),
            }
            Null {
                name: "test.null", params: u32, result: u32, handler: null,
                reply: |n| json!(n), whole_body: true, example: 1, registry: Value::Null,
            }
        }
        #[test]
        fn the_list_of_daemons_may_end_with_a_comma() {
            assert_eq!(SOCKETS, &["test-daemon", "other-daemon"]);
        }
        #[test]
        fn a_generated_entry_names_no_field_that_the_reply_does_not_have() {
            let entry = Method::Generated.registry_entry();
            assert_eq!(entry["params_example"], 1);
            assert_eq!(entry.get("response_key"), None);
        }
        #[test]
        #[should_panic = "the `registry` of `test.text` is not a JSON object"]
        fn an_entry_by_hand_that_is_a_text_is_refused_by_name() {
            Method::Text.registry_entry();
        }
        #[test]
        #[should_panic = "the `registry` of `test.null` is not a JSON object"]
        fn an_entry_by_hand_that_is_null_is_refused_by_name() {
            Method::Null.registry_entry();
        }
    }
}
