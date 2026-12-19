//! A fake backend: an in-memory library, engine hot cues and jobs, enough to drive every executor path.

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use mint_studio_control::{
    compile, contract_schema, Backend, BackendError, BackendResult, Call, Domain, JobHandle, Response, Scope, Workspace,
};
use serde_json::{json, Value};

pub const T1: &str = "01HZX3K9Q2V7M4T8B6N5C1D0E1";
pub const T2: &str = "01HZX3K9Q2V7M4T8B6N5C1D0E2";
pub const T3: &str = "01HZX3K9Q2V7M4T8B6N5C1D0E3";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub ratings: BTreeMap<String, i64>,
    pub crates: BTreeMap<String, String>,
    pub next_uid: u32,
}

#[derive(Debug, Default)]
pub struct State {
    pub library: Library,
    /// (deck, index) → position
    pub hotcues: BTreeMap<(u64, u64), f64>,
    pub engine_log: Vec<String>,
    pub workspace: Option<Workspace>,
    pub fail: HashSet<String>,
    pub last_search_limit: Option<u64>,
    pub transactions: u32,
    pub rollbacks: u32,
}

#[derive(Default)]
pub struct Fake {
    pub state: Mutex<State>,
}

impl Fake {
    pub fn new() -> Self {
        let fake = Fake::default();
        {
            let mut s = fake.state.lock().unwrap();
            for uid in [T1, T2, T3] {
                s.library.ratings.insert(uid.to_owned(), 0);
            }
        }
        fake
    }

    pub fn with_workspace(self, workspace: Workspace) -> Self {
        self.state.lock().unwrap().workspace = Some(workspace);
        self
    }

    pub fn fail_on(&self, command: &str) {
        self.state.lock().unwrap().fail.insert(command.to_owned());
    }

    pub fn rating(&self, uid: &str) -> i64 {
        self.state.lock().unwrap().library.ratings[uid]
    }

    pub fn library(&self) -> Library {
        self.state.lock().unwrap().library.clone()
    }

    pub fn hotcue(&self, deck: u64, index: u64) -> Option<f64> {
        self.state.lock().unwrap().hotcues.get(&(deck, index)).copied()
    }

    fn failing(&self, call: &Call) -> BackendResult<()> {
        if self.state.lock().unwrap().fail.contains(&call.spec.id) {
            let domain = match call.spec.scope {
                Scope::Engine => Domain::Engine,
                Scope::Library => Domain::Library,
                Scope::App => Domain::App,
            };
            return Err(BackendError::owner(domain, "not_found", format!("{} failed in the fake", call.spec.id)));
        }
        Ok(())
    }
}

fn uids(params: &Value) -> Vec<String> {
    params["uids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn track(uid: &str, n: usize) -> Value {
    json!({
        "uid": uid,
        "meta": {"title": format!("Fictional tune {n}"), "artist": "Test Artist", "bpm": 120.0 + n as f64, "key": {"tonic": n % 12, "mode": "minor"}},
        "analysis": {"energy": 0.5, "bpm": 120.0},
        "locations": []
    })
}

impl Backend for Fake {
    fn engine(&self, call: &Call) -> BackendResult<Value> {
        self.failing(call)?;
        let mut s = self.state.lock().unwrap();
        let deck = call.params["deck"].as_u64().unwrap_or(0);
        match call.spec.id.as_str() {
            "deck.play" if deck == 3 => return Err(BackendError::owner(Domain::Engine, "deck_empty", "Deck 3 has no track.")),
            "deck.hotcue.set" => {
                let index = call.params["index"].as_u64().unwrap();
                let position = call.params["position"]["ms"].as_f64().unwrap_or(1.0);
                s.hotcues.insert((deck, index), position);
            }
            _ => {}
        }
        s.engine_log.push(call.spec.id.clone());
        Ok(json!({"applied_frame": s.engine_log.len() * 512}))
    }

    fn library(&self, call: &Call) -> BackendResult<Value> {
        self.failing(call)?;
        let mut s = self.state.lock().unwrap();
        match call.spec.id.as_str() {
            "track.rate" => {
                let uids = uids(call.params);
                let rating = call.params["rating"].as_i64().unwrap();
                for uid in &uids {
                    match s.library.ratings.get_mut(uid) {
                        Some(r) => *r = rating,
                        None => return Err(BackendError::owner(Domain::Library, "not_found", format!("No track {uid}."))),
                    }
                }
                Ok(json!({"updated": uids.len()}))
            }
            "crate.create" => {
                s.library.next_uid += 1;
                let uid = format!("01HZX3K9Q2V7M4T8B6N5C1D{:03}", s.library.next_uid);
                s.library.crates.insert(uid.clone(), call.params["name"].as_str().unwrap().to_owned());
                Ok(json!({"uid": uid}))
            }
            "track.show" => Ok(json!({"tracks": uids(call.params).iter().map(|u| json!({"uid": u, "rating": s.library.ratings.get(u)})).collect::<Vec<_>>()})),
            "library.search" => {
                s.last_search_limit = call.params["query"]["limit"].as_u64();
                let tracks: Vec<Value> = [T1, T2, T3].iter().enumerate().map(|(n, u)| track(u, n)).collect();
                Ok(json!({"revision": 7, "total": 3, "tracks": tracks, "next": null}))
            }
            "library.suggest" => Ok(json!({"suggestions": [{"track": T2, "score": 0.9}]})),
            "crate.build" => Ok(json!({"uid": "01HZX3K9Q2V7M4T8B6N5C1D999", "tracks": 2})),
            other => Ok(json!({"ran": other})),
        }
    }

    fn app(&self, call: &Call) -> BackendResult<Value> {
        self.failing(call)?;
        let s = self.state.lock().unwrap();
        match call.spec.id.as_str() {
            "app.inspect" => Ok(json!({
                "library": {"revision": 7, "tracks": s.library.ratings.len(), "analyzed": 2, "with_stems": 1, "crates": s.library.crates.len(), "smart_crates": 0, "sets": 0, "clips": 0},
                "workspace": s.workspace.unwrap_or(Workspace::Studio),
                "decks": [{"deck": 1, "loaded": true, "track": T1, "title": "Fictional tune 0", "playing": true, "on_air": true, "bpm": 124.0}],
                "clock": {"bpm": 124.0, "beat": 1.0, "bar": 3, "beats_per_bar": 4, "source": "deck", "master_deck": 1},
                "mixer": {"crossfader": 0.0, "master_gain": 1.0},
                "grid": {"quantize": "bar", "pads": []},
                "output": {"mode": "none", "host": null, "master": null, "cue": null, "sample_rate": 48000, "granted_frames": 256, "reported_latency_ms": 0.0}
            })),
            _ => Ok(Value::Null),
        }
    }

    fn job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value> {
        self.failing(call)?;
        if call.params["force"] == json!(true) {
            // Runs until cancelled (or 10 s, so a broken test cannot hang).
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(10) {
                if job.is_cancelled() {
                    return Err(BackendError::Cancelled);
                }
                thread::sleep(Duration::from_millis(5));
            }
            return Err(BackendError::Internal("the fake job was never cancelled".into()));
        }
        let total = 5;
        for done in 1..=total {
            job.progress(done, Some(total));
            thread::sleep(Duration::from_millis(2));
        }
        Ok(json!({"done": total, "failed": 0}))
    }

    fn snapshot(&self, call: &Call) -> BackendResult<Value> {
        let s = self.state.lock().unwrap();
        match call.spec.id.as_str() {
            "track.rate" => Ok(json!(uids(call.params).iter().map(|u| (u.clone(), json!(s.library.ratings.get(u)))).collect::<serde_json::Map<_, _>>())),
            "deck.hotcue.set" => {
                let key = (call.params["deck"].as_u64().unwrap(), call.params["index"].as_u64().unwrap());
                Ok(json!(s.hotcues.get(&key)))
            }
            _ => Ok(Value::Null),
        }
    }

    fn revert(&self, call: &Call, snapshot: &Value, result: &Value) -> BackendResult<()> {
        let mut s = self.state.lock().unwrap();
        match call.spec.id.as_str() {
            "track.rate" => {
                for (uid, rating) in snapshot.as_object().unwrap() {
                    s.library.ratings.insert(uid.clone(), rating.as_i64().unwrap());
                }
            }
            "crate.create" => {
                let uid = result["uid"].as_str().unwrap();
                if s.library.crates.remove(uid).is_none() {
                    return Err(BackendError::owner(Domain::Library, "not_found", format!("No crate {uid}.")));
                }
            }
            "deck.hotcue.set" => {
                let key = (call.params["deck"].as_u64().unwrap(), call.params["index"].as_u64().unwrap());
                match snapshot.as_f64() {
                    Some(previous) => s.hotcues.insert(key, previous),
                    None => s.hotcues.remove(&key),
                };
            }
            other => return Err(BackendError::Internal(format!("the fake cannot revert {other}"))),
        }
        Ok(())
    }

    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
        let before = {
            let mut s = self.state.lock().unwrap();
            s.transactions += 1;
            s.library.clone()
        };
        let commit = body(self);
        if !commit {
            let mut s = self.state.lock().unwrap();
            s.library = before;
            s.rollbacks += 1;
        }
        Ok(commit)
    }

    fn workspace(&self) -> Option<Workspace> {
        self.state.lock().unwrap().workspace
    }
}

/// Asserts the response is a valid `control-response`.
pub fn assert_contract(response: &Response) -> Value {
    let value = serde_json::to_value(response).unwrap();
    let validator = compile(contract_schema("control-response.schema.json")).unwrap();
    let errors: Vec<String> = validator.iter_errors(&value).map(|e| format!("{} at {}", e, e.instance_path)).collect();
    assert!(errors.is_empty(), "{value} breaks control-response: {errors:?}");
    value
}
