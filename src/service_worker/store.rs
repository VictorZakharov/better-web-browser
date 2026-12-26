//! Registrations on disk. Each change replaces the whole file, so a crash leaves the old one.

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const FORMAT_VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredScript {
    pub headers: Vec<(String, String)>,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWorker {
    pub url: String,
    pub module: bool,
    pub handles_fetch: bool,
    /// The worker's script and every script it imported, by URL.
    pub scripts: BTreeMap<String, StoredScript>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredRegistration {
    pub scope: String,
    pub update_via_cache: String,
    pub waiting: Option<StoredWorker>,
    pub active: Option<StoredWorker>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Disk {
    format_version: u32,
    registrations: Vec<StoredRegistration>,
}

pub struct RegistrationStore {
    path: PathBuf,
    writing: Mutex<()>,
}

impl RegistrationStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            writing: Mutex::new(()),
        }
    }

    /// Reads the saved registrations. An unreadable file only costs offline copies, which sites
    /// register again, so it must not stop the browser.
    pub fn load(&self) -> Vec<StoredRegistration> {
        let small = fs::metadata(&self.path).is_ok_and(|file| file.len() <= MAX_FILE_BYTES);
        small
            .then(|| fs::read(&self.path).ok())
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Disk>(&bytes).ok())
            .filter(|disk| disk.format_version == FORMAT_VERSION)
            .map(|disk| disk.registrations)
            .unwrap_or_default()
    }

    /// Saves what `snapshot` returns. It is called when this write's turn comes, so that writes
    /// from several threads cannot leave an older state behind.
    pub fn save(&self, snapshot: impl FnOnce() -> Vec<StoredRegistration>) -> Result<(), String> {
        let _writing = self
            .writing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let disk = Disk {
            format_version: FORMAT_VERSION,
            registrations: snapshot(),
        };
        let bytes = serde_json::to_vec(&disk).map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension("json.tmp");
        let written = fs::File::create(&temporary)
            .and_then(|mut file| file.write_all(&bytes).and_then(|_| file.sync_all()))
            .and_then(|_| fs::rename(&temporary, &self.path));
        written.map_err(|error| format!("save service workers: {error}"))
    }
}

fn to_base64<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn from_base64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(serde::de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("breeze-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn registrations_survive_a_restart() {
        let path = path("service-workers");
        let registration = StoredRegistration {
            scope: "https://example.test/".into(),
            update_via_cache: "imports".into(),
            waiting: None,
            active: Some(StoredWorker {
                url: "https://example.test/sw.js".into(),
                module: false,
                handles_fetch: true,
                scripts: BTreeMap::from([(
                    "https://example.test/sw.js".into(),
                    StoredScript {
                        headers: vec![("content-type".into(), "text/javascript".into())],
                        body: vec![0, 159, 255],
                    },
                )]),
            }),
        };
        let store = RegistrationStore::new(path.clone());
        store.save(|| vec![registration.clone()]).unwrap();
        store.save(|| vec![registration.clone()]).unwrap();
        assert_eq!(RegistrationStore::new(path.clone()).load(), [registration]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_missing_or_damaged_file_is_an_empty_store() {
        let path = path("damaged-service-workers");
        assert!(RegistrationStore::new(path.clone()).load().is_empty());
        fs::write(&path, b"{\"formatVersion\":1,").unwrap();
        assert!(RegistrationStore::new(path.clone()).load().is_empty());
        fs::remove_file(path).unwrap();
    }
}
