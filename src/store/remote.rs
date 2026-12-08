//! HTTP client of `rt server` (API: see src/server.rs).

use super::{Query, Store, StoreError};
use crate::frame::{Frame, Running, Tag};
use chrono::NaiveDateTime;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::Duration;
use ureq::http::Response;
use ureq::{Body, RequestBuilder};

pub struct RemoteStore {
    url: String,
    token: Option<String>,
    agent: ureq::Agent,
}

impl RemoteStore {
    pub fn new(url: &str, token: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            url: url.trim_end_matches('/').to_string(),
            token,
            agent,
        }
    }

    fn auth<B>(&self, r: RequestBuilder<B>) -> RequestBuilder<B> {
        match &self.token {
            Some(t) => r.header("Authorization", format!("Bearer {t}")),
            None => r,
        }
    }

    fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, StoreError> {
        let r = self.auth(self.agent.get(format!("{}{path}", self.url)));
        let r = query.iter().fold(r, |r, (k, v)| r.query(k, v));
        self.parse(r.call())
    }

    fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: serde_json::Value,
    ) -> Result<T, StoreError> {
        self.parse(
            self.auth(self.agent.post(format!("{}{path}", self.url)))
                .send_json(body),
        )
    }

    /// 2xx → `T`; 401 → unauthorized; other errors → the server's `StoreError` if it sent one.
    fn parse<T: DeserializeOwned>(
        &self,
        r: Result<Response<Body>, ureq::Error>,
    ) -> Result<T, StoreError> {
        let backend = |e: &dyn std::fmt::Display| {
            let url = crate::settings::sans_credentials(&self.url);
            StoreError::Backend(format!("remote {url}: {e}"))
        };
        let mut r = r.map_err(|e| backend(&e))?;
        let status = r.status();
        if status.is_success() {
            return r.body_mut().read_json().map_err(|e| backend(&e));
        }
        if status.as_u16() == 401 {
            return Err(backend(&"401 unauthorized"));
        }
        let body = r.body_mut().read_to_string().unwrap_or_default();
        Err(serde_json::from_str(&body).unwrap_or_else(|_| backend(&format!("{status} {body}"))))
    }
}

/// The wire format of `NaiveDateTime` (as serde writes it).
fn ts(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.f").to_string()
}

impl Store for RemoteStore {
    fn running(&self) -> Result<Option<Running>, StoreError> {
        self.get("/v1/running", &[])
    }

    fn start(&self, tags: Vec<Tag>, at: NaiveDateTime) -> Result<Option<Frame>, StoreError> {
        self.post("/v1/start", json!({ "tags": tags, "at": at }))
    }

    fn stop(&self, at: NaiveDateTime) -> Result<Frame, StoreError> {
        self.post("/v1/stop", json!({ "at": at }))
    }

    fn frames(&self, q: &Query) -> Result<Vec<Frame>, StoreError> {
        let mut query: Vec<(&str, String)> = q.tags.iter().map(|t| ("tag", t.clone())).collect();
        query.extend(q.from.map(|t| ("from", ts(t))));
        query.extend(q.to.map(|t| ("to", ts(t))));
        self.get("/v1/frames", &query)
    }

    fn update(
        &self,
        id: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        tags: Vec<Tag>,
    ) -> Result<Frame, StoreError> {
        self.parse(
            self.auth(self.agent.put(format!("{}/v1/frames/{id}", self.url)))
                .send_json(json!({ "start": start, "end": end, "tags": tags })),
        )
    }

    fn delete(&self, id: &str) -> Result<Frame, StoreError> {
        self.parse(
            self.auth(self.agent.delete(format!("{}/v1/frames/{id}", self.url)))
                .call(),
        )
    }
}
