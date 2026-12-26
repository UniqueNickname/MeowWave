use reqwest::{RequestBuilder, Response};

pub(crate) async fn send(request: RequestBuilder) -> reqwest::Result<Response> {
    #[cfg(test)]
    if let Some(response) = fixture::response(&request) {
        return Ok(response);
    }
    request.send().await
}

pub(crate) async fn canceled(current: &impl Fn() -> bool) {
    while current() {
        tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use std::{cell::RefCell, collections::VecDeque};

    use reqwest::{RequestBuilder, ResponseBuilderExt};

    pub(crate) struct Step {
        pub method: &'static str,
        pub host: &'static str,
        pub path: &'static str,
        pub content_type: &'static str,
        pub body: Vec<u8>,
    }

    #[derive(Default)]
    struct Fixture {
        responses: VecDeque<Step>,
        statuses: VecDeque<u16>,
        extractor: VecDeque<(String, Vec<u8>)>,
        contacts: Vec<String>,
    }

    thread_local! {
        static ACTIVE: RefCell<Option<Fixture>> = const { RefCell::new(None) };
    }

    pub(crate) fn run<T>(
        steps: Vec<Step>,
        extractor: Vec<(String, Vec<u8>)>,
        action: impl FnOnce() -> T,
    ) -> T {
        run_with_statuses(steps, extractor, vec![], action)
    }

    pub(crate) fn run_with_statuses<T>(
        steps: Vec<Step>,
        extractor: Vec<(String, Vec<u8>)>,
        statuses: Vec<u16>,
        action: impl FnOnce() -> T,
    ) -> T {
        ACTIVE.with_borrow_mut(|active| {
            assert!(active.is_none());
            *active = Some(Fixture {
                responses: steps.into(),
                statuses: statuses.into(),
                extractor: extractor.into(),
                contacts: Vec::new(),
            });
        });
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                ACTIVE.with_borrow_mut(|fixture| {
                    let remaining = fixture.take().unwrap();
                    if !std::thread::panicking() {
                        assert!(
                            remaining.responses.is_empty(),
                            "missing fixture HTTP requests"
                        );
                        assert!(
                            remaining.statuses.is_empty(),
                            "unused fixture HTTP statuses"
                        );
                        assert!(
                            remaining.extractor.is_empty(),
                            "missing extractor invocation"
                        );
                    }
                });
            }
        }
        let _clear = Clear;
        action()
    }

    pub(super) fn response(builder: &RequestBuilder) -> Option<reqwest::Response> {
        ACTIVE.with_borrow_mut(|active| {
            let fixture = active.as_mut()?;
            let expected = fixture
                .responses
                .pop_front()
                .expect("unexpected HTTP request");
            let req = builder.try_clone().unwrap().build().unwrap();
            assert_eq!(req.method().as_str(), expected.method);
            assert_eq!(req.url().host_str(), Some(expected.host));
            assert_eq!(req.url().path(), expected.path);
            fixture.contacts.push(expected.host.to_owned());
            Some(
                http::Response::builder()
                    .status(fixture.statuses.pop_front().unwrap_or(200))
                    .header("content-type", expected.content_type)
                    .header("content-length", expected.body.len())
                    .url(req.url().clone())
                    .body(expected.body)
                    .unwrap()
                    .into(),
            )
        })
    }

    pub(crate) fn contacts() -> Vec<String> {
        ACTIVE.with_borrow(|active| active.as_ref().unwrap().contacts.clone())
    }

    pub(crate) fn extractor_output(command: &std::process::Command) -> Option<Vec<u8>> {
        ACTIVE.with_borrow_mut(|active| {
            let fixture = active.as_mut()?;
            let (expected, bytes) = fixture
                .extractor
                .pop_front()
                .expect("unexpected extractor invocation");
            assert_eq!(
                command.get_args().last().and_then(|arg| arg.to_str()),
                Some(expected.as_str())
            );
            fixture.contacts.push(expected);
            Some(bytes)
        })
    }
}
