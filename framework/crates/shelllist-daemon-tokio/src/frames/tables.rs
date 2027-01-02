//! From the tables of an api to the listener.
use shelllist_daemon_core::{
    api,
    socket::{Ended, Refused},
};

/// Serves the tables of an api: it makes the [`FrameService`](crate::frames::FrameService) of a
/// daemon from the `Handler`s that the daemon has for them.
///
/// ```ignore
/// shelllist_daemon_tokio::serve_tables! {
///     service: Lamps;
///     daemon: lamp_api::LampDaemon;
///     tables: [lamp_api::lamp, lamp_api::safe];
///     enter: entered;
///     gone: release;
/// }
/// ```
///
/// - `service` is the type that has the handlers, and `daemon` whom the callers name.
/// - `tables` are the modules of the declarations. One that is left out is not served, and
///   its callers hear [`NotDone::NotServed`](shelllist_daemon_core::socket::NotDone::NotServed).
///   Two with the same number do not compile.
/// - `enter` can be left out. It is a function of the service, `async fn(&self) ->
///   Option<T>`, and is called before every method. What it gives is kept until the method
///   has ended, also when nobody waits for its answer any more: so the end of a daemon can
///   wait for its work. `None` means that the daemon is going away.
/// - `gone` can be left out. It is a function of the service, `async fn(&self, &Caller)`, see
///   [`FrameService::gone`](crate::frames::FrameService::gone).
///
/// `tests/sample_daemon.rs` is a whole daemon to copy from.
#[macro_export]
macro_rules! serve_tables {
    (
        service: $service:ty;
        daemon: $daemon:ty;
        tables: [$($($table:ident)::+),+ $(,)?];
        $(enter: $enter:ident;)?
        $(gone: $gone:ident;)?
    ) => {
        const _: () = {
            use $crate::frames::of_the_macro as framework;
            use framework::{Body, NotDone};

            framework::one_number_each(&[$($($table)::+::TABLE),+]);

            impl framework::FrameService for $service {
                const OPENING: framework::Opening = <$daemon as framework::Daemon>::OPENING;
                const LARGEST: framework::Largest = {
                    let mut largest = framework::Largest::NOTHING;
                    $({
                        use $($table)::+::{Method, Stream};
                        let mut at = 0;
                        while at < Method::ALL.len() {
                            largest = largest.or(framework::Largest {
                                request: Method::ALL[at].most_params(),
                                answer: Method::ALL[at].most_answer(),
                                ..framework::Largest::NOTHING
                            });
                            at += 1;
                        }
                        let mut at = 0;
                        while at < Stream::ALL.len() {
                            largest = largest.or(framework::Largest {
                                state: Stream::ALL[at].most_event(),
                                part: Stream::ALL[at].most_part(),
                                ..framework::Largest::NOTHING
                            });
                            at += 1;
                        }
                    })+
                    largest
                };

                fn method(&self, number: u16) -> Option<framework::ServedMethod> {
                    $(if let Some(method) = $($table)::+::Method::from_number(number) {
                        let then = method.then().map($($table)::+::Stream::number);
                        let (name, policy) = (method.name(), method.policy());
                        return Some(framework::ServedMethod::new(name, policy, then));
                    })+
                    None
                }

                fn stream(&self, number: u16) -> Option<framework::ServedStream> {
                    $(if let Some(stream) = $($table)::+::Stream::from_number(number) {
                        let (name, part) = (stream.name(), stream.most_part());
                        return Some(framework::ServedStream { name, part });
                    })+
                    None
                }

                async fn call(
                    &self,
                    asker: framework::Asker,
                    number: u16,
                    parameters: Body,
                ) -> Body {
                    $(let Some(_entered) = self.$enter().await else {
                        return framework::turned_away(NotDone::Stopping);
                    };)?
                    $(if let Some(method) = $($table)::+::Method::from_number(number) {
                        let Ok(request) = $($table)::+::Request::read(method, &parameters) else {
                            return framework::turned_away(NotDone::Unreadable);
                        };
                        // It may hold a secret, and is not needed any more.
                        drop(parameters);
                        let answer = request.answer(self, asker).await;
                        return answer.unwrap_or_else(framework::lost);
                    })+
                    framework::turned_away(NotDone::NotServed)
                }

                async fn watch(
                    &self,
                    caller: &framework::Caller,
                    number: u16,
                    part: &Body,
                ) -> Result<framework::Watched, Body> {
                    $(if let Some(stream) = $($table)::+::Stream::from_number(number) {
                        let asked = $($table)::+::Watched::read(stream, part)
                            .map_err(|_| framework::not_begun(NotDone::Unreadable))?;
                        return asked.begin(self, framework::asker(caller)).await;
                    })+
                    Err(framework::not_begun(NotDone::NotServed))
                }

                $(async fn gone(&self, caller: &framework::Caller) {
                    <$service>::$gone(self, caller).await;
                })?
            }
        };
    };
}

/// For [`serve_tables!`](crate::serve_tables) alone.
#[doc(hidden)]
pub mod of_the_macro {
    pub use super::super::{
        Asker, Caller, FrameService, Largest, ServedMethod, ServedStream, Watched,
    };
    use super::{Ended, Refused, api};
    pub use shelllist_daemon_core::{
        api::{Daemon, lost, of_the_macro::one_number_each},
        socket::{Body, NotDone, Opening},
    };

    #[must_use]
    pub fn turned_away(why: NotDone) -> Body {
        api::refusal(&Refused::NotDone(why))
    }

    #[must_use]
    pub fn not_begun(why: NotDone) -> Body {
        api::ended(&Ended::Refused(Refused::NotDone(why)))
    }

    /// Nothing follows a watch, so here it only says who it is.
    #[must_use]
    pub fn asker(caller: &Caller) -> Asker {
        Asker::new(caller.clone())
    }
}
