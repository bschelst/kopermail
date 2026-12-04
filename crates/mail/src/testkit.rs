// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A fake server for the tests: answers by path prefix and keeps every request.

use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use session::FetchRequest;

use crate::api::MailApi;

#[derive(Default)]
pub(crate) struct Routes {
    /// first matching prefix wins, Err is a http status
    pub routes: Vec<(String, Result<Value, u16>)>,
    pub calls: Mutex<Vec<FetchRequest>>,
}

impl Routes {
    pub fn new(routes: Vec<(&str, Result<Value, u16>)>) -> Self {
        Self {
            routes: routes.into_iter().map(|(p, r)| (p.to_owned(), r)).collect(),
            calls: Mutex::default(),
        }
    }

    pub fn paths(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }
}

impl MailApi for Routes {
    async fn get_json(&self, path: &str) -> Result<Value> {
        self.request(FetchRequest::get(path))
            .await?
            .context("empty answer where json was expected")
    }

    async fn request(&self, req: FetchRequest) -> Result<Option<Value>> {
        let path = req.path.clone();
        self.calls.lock().unwrap().push(req);
        match self
            .routes
            .iter()
            .find(|(p, _)| path.starts_with(p.as_str()))
        {
            Some((_, Ok(Value::Null))) => Ok(None),
            Some((_, Ok(v))) => Ok(Some(v.clone())),
            Some((_, Err(code))) => bail!("{path} gave http {code}: {{}}"),
            None => bail!("{path} gave http 404: no route"),
        }
    }
}
