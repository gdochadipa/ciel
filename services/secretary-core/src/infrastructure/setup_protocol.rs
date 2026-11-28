//! Mutual proof for the private loopback setup channel; no plaintext bearer keys.
use crate::{
    application::setup::SetupCommand,
    domain::error::{CoreError, ErrorKind},
};
use ring::hmac;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Mutex};

const SERVER: &[u8] = b"ciel.setup.server.v1\0";
const REQUEST: &[u8] = b"ciel.setup.request.v1\0";
const RESPONSE: &[u8] = b"ciel.setup.response.v1\0";
const MAX_NONCES: usize = 4096;

/// Per-process authenticated setup channel, bound to one configured agent.
pub struct SetupProtocol {
    key: hmac::Key,
    generation: String,
    agent: String,
    owner: String,
    used: Mutex<HashSet<String>>,
}
/// Authenticated input; never serialized into model output.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupFrame {
    /// Expected current process generation.
    pub generation: String,
    /// One fresh native UUID per dispatch, including observations.
    pub nonce: String,
    /// Private configured agent identity, not a model argument.
    pub agent_id: String,
    /// Strict bounded application request.
    pub command: SetupCommand,
}
fn denied() -> CoreError {
    CoreError(ErrorKind::Unauthorized, "setup_authentication_failed")
}
impl SetupProtocol {
    /// Construct a generation-bound protocol from an operator-managed 256-bit key.
    ///
    /// # Errors
    /// Rejects invalid generations, agents or key encodings; never returns the key.
    pub fn new(
        secret: &str,
        generation: String,
        owner: String,
        agent: String,
    ) -> Result<Self, CoreError> {
        if secret.len() != 64
            || !secret
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            || uuid::Uuid::parse_str(&generation).is_err()
            || agent.is_empty()
            || agent.len() > 256
            || agent.chars().any(char::is_control)
            || owner.is_empty()
            || owner.len() > 256
            || owner.chars().any(char::is_control)
        {
            return Err(denied());
        }
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
            generation,
            agent,
            owner,
            used: Mutex::new(HashSet::new()),
        })
    }
    /// Proof of possession verified by native composition before sending a request.
    pub fn challenge(&self) -> Value {
        json!({"generation":self.generation,"proof":self.sign(&[SERVER,self.generation.as_bytes(),b"\0",self.owner.as_bytes(),b"\0",self.agent.as_bytes()])})
    }
    /// Authenticate exact bytes before strict decoding; consume each nonce once.
    ///
    /// # Errors
    /// Rejects invalid proofs, duplicate keys, foreign bindings, replays or capacity.
    pub fn accept(&self, bytes: &[u8], proof: &str) -> Result<SetupFrame, CoreError> {
        if bytes.len() > 32 * 1024 {
            return Err(denied());
        }
        let tag = hex(proof).ok_or_else(denied)?;
        let mut message = Vec::with_capacity(REQUEST.len() + bytes.len());
        message.extend_from_slice(REQUEST);
        message.extend_from_slice(bytes);
        hmac::verify(&self.key, &message, &tag).map_err(|_| denied())?;
        let frame: SetupFrame = super::config::decode(bytes).map_err(|_| denied())?;
        if frame.generation != self.generation
            || frame.agent_id != self.agent
            || uuid::Uuid::parse_str(&frame.nonce).is_err()
        {
            return Err(denied());
        }
        let mut used = self.used.lock().map_err(|_| denied())?;
        if used.contains(&frame.nonce) {
            return Err(CoreError(ErrorKind::Conflict, "setup_request_replayed"));
        }
        if used.len() >= MAX_NONCES {
            return Err(CoreError(ErrorKind::Unavailable, "setup_protocol_capacity"));
        }
        used.insert(frame.nonce.clone());
        Ok(frame)
    }
    /// Bind response bytes/status to this exact accepted native request.
    pub fn response_proof(&self, nonce: &str, status: u16, bytes: &[u8]) -> String {
        self.sign(&[
            RESPONSE,
            nonce.as_bytes(),
            b"\0",
            status.to_string().as_bytes(),
            b"\0",
            bytes,
        ])
    }
    fn sign(&self, parts: &[&[u8]]) -> String {
        let mut context = hmac::Context::with_key(&self.key);
        for part in parts {
            context.update(part);
        }
        context
            .sign()
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}
fn hex(proof: &str) -> Option<[u8; 32]> {
    if proof.len() != 64 {
        return None;
    }
    let mut bytes = [0; 32];
    for (out, pair) in bytes.iter_mut().zip(proof.as_bytes().chunks_exact(2)) {
        *out = char::from(pair[0])
            .to_digit(16)?
            .checked_mul(16)?
            .checked_add(char::from(pair[1]).to_digit(16)?)? as u8;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn protocol() -> SetupProtocol {
        SetupProtocol::new(
            &"1".repeat(64),
            uuid::Uuid::new_v4().to_string(),
            "owner".into(),
            "agent".into(),
        )
        .unwrap()
    }
    fn body(p: &SetupProtocol, agent: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"generation":p.generation,"nonce":uuid::Uuid::new_v4().to_string(),"agent_id":agent,"command":{"action":"status"}})).unwrap()
    }
    #[test]
    fn authenticates_bytes_and_rejects_foreign_agent_replay_generation_and_duplicate_keys() {
        let p = protocol();
        let bytes = body(&p, "agent");
        let proof = p.sign(&[REQUEST, &bytes]);
        let f = p.accept(&bytes, &proof).unwrap();
        assert_eq!(f.agent_id, "agent");
        assert_eq!(
            p.accept(&bytes, &proof).err().unwrap().1,
            "setup_request_replayed"
        );
        let bytes = body(&p, "other");
        assert_eq!(
            p.accept(&bytes, &p.sign(&[REQUEST, &bytes]))
                .err()
                .unwrap()
                .1,
            "setup_authentication_failed"
        );
        let bytes = body(&p, "agent");
        assert!(p.accept(&bytes, &"0".repeat(64)).is_err());
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["generation"] = json!(uuid::Uuid::new_v4().to_string());
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(p.accept(&bytes, &p.sign(&[REQUEST, &bytes])).is_err());
        let bytes = br#"{"generation":"one","generation":"two"}"#;
        assert!(p.accept(bytes, &p.sign(&[REQUEST, bytes])).is_err());
        assert_ne!(
            p.response_proof(&f.nonce, 200, b"ok"),
            p.response_proof(&f.nonce, 500, b"ok")
        );
        assert_ne!(
            p.response_proof(&f.nonce, 200, b"ok"),
            p.response_proof(&uuid::Uuid::new_v4().to_string(), 200, b"ok")
        );
        assert_ne!(p.challenge(), protocol().challenge());
    }
    #[test]
    fn capacity_does_not_evict_live_nonce() {
        let p = protocol();
        for _ in 0..MAX_NONCES {
            let bytes = body(&p, "agent");
            p.accept(&bytes, &p.sign(&[REQUEST, &bytes])).unwrap();
        }
        let bytes = body(&p, "agent");
        assert_eq!(
            p.accept(&bytes, &p.sign(&[REQUEST, &bytes]))
                .err()
                .unwrap()
                .1,
            "setup_protocol_capacity"
        );
    }
}
