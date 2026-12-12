//! Role-separated mutual proof for the consent-only loopback controller.
use crate::domain::{
    error::{CoreError, ErrorKind},
    permission::{PermissionBinding, PermissionCommand},
};
use ring::hmac;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Mutex};

pub(crate) const MAX_BYTES: usize = 32 * 1024;
const MAX_NONCES: usize = 4096;

#[derive(Clone, Copy)]
pub(crate) enum Role {
    Native,
    Operator,
}
impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Operator => "operator",
        }
    }
    pub(crate) fn permits(self, command: &PermissionCommand) -> bool {
        match self {
            Self::Native => matches!(
                command,
                PermissionCommand::Propose(_)
                    | PermissionCommand::Inspect { .. }
                    | PermissionCommand::InspectProposal { .. }
                    | PermissionCommand::PrepareDelivery { .. }
                    | PermissionCommand::Delivery(_)
                    | PermissionCommand::Decide(_)
            ),
            Self::Operator => matches!(
                command,
                PermissionCommand::Register { .. }
                    | PermissionCommand::Revoke { .. }
                    | PermissionCommand::Inspect { .. }
                    | PermissionCommand::InspectProposal { .. }
            ),
        }
    }
}
struct RoleKey {
    key: hmac::Key,
    used: Mutex<HashSet<String>>,
}
/// Native-only protocol material; never serializable or exposed through model metadata.
pub struct PermissionProtocol {
    native: RoleKey,
    operator: RoleKey,
    generation: String,
    binding: PermissionBinding,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub generation: String,
    pub nonce: String,
    pub binding: PermissionBinding,
    pub command: PermissionCommand,
}
fn denied() -> CoreError {
    CoreError(ErrorKind::Unauthorized, "permission_authentication_failed")
}
impl PermissionProtocol {
    /// Compose independently provisioned native/operator keys and a process generation.
    /// # Errors
    /// Rejects malformed/equal keys, invalid identities or a non-UUID generation.
    pub fn new(
        native: &str,
        operator: &str,
        generation: String,
        binding: PermissionBinding,
    ) -> Result<Self, CoreError> {
        binding.validate()?;
        if native == operator
            || [native, operator].iter().any(|key| {
                key.len() != 64
                    || !key
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            })
            || uuid::Uuid::parse_str(&generation).is_err()
        {
            return Err(denied());
        }
        let key = |secret: &str| RoleKey {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
            used: Mutex::new(HashSet::new()),
        };
        Ok(Self {
            native: key(native),
            operator: key(operator),
            generation,
            binding,
        })
    }
    pub(crate) fn binding(&self) -> &PermissionBinding {
        &self.binding
    }
    fn role(&self, role: Role) -> &RoleKey {
        match role {
            Role::Native => &self.native,
            Role::Operator => &self.operator,
        }
    }
    pub(crate) fn challenge(&self, role: Role) -> Value {
        json!({"generation":self.generation,"proof":self.sign(role,&[b"ciel.permission.server.v1\0",role.name().as_bytes(),b"\0",self.generation.as_bytes(),b"\0",self.binding.owner.as_bytes(),b"\0",self.binding.agent.as_bytes(),b"\0",self.binding.deployment.as_bytes()])})
    }
    pub(crate) fn accept(&self, role: Role, bytes: &[u8], proof: &str) -> Result<Frame, CoreError> {
        if bytes.len() > MAX_BYTES {
            return Err(denied());
        }
        let tag = hex(proof).ok_or_else(denied)?;
        let mut message = Vec::with_capacity(bytes.len() + 64);
        message.extend_from_slice(b"ciel.permission.request.v1\0");
        message.extend_from_slice(role.name().as_bytes());
        message.push(0);
        message.extend_from_slice(bytes);
        hmac::verify(&self.role(role).key, &message, &tag).map_err(|_| denied())?;
        let frame: Frame = super::config::decode(bytes).map_err(|_| denied())?;
        if frame.generation != self.generation
            || frame.binding != self.binding
            || uuid::Uuid::parse_str(&frame.nonce).is_err()
        {
            return Err(denied());
        }
        let mut used = self.role(role).used.lock().map_err(|_| denied())?;
        if used.len() >= MAX_NONCES || !used.insert(frame.nonce.clone()) {
            return Err(denied());
        }
        Ok(frame)
    }
    pub(crate) fn response_proof(
        &self,
        role: Role,
        nonce: &str,
        status: u16,
        bytes: &[u8],
    ) -> String {
        self.sign(
            role,
            &[
                b"ciel.permission.response.v1\0",
                role.name().as_bytes(),
                b"\0",
                self.generation.as_bytes(),
                b"\0",
                nonce.as_bytes(),
                b"\0",
                status.to_string().as_bytes(),
                b"\0",
                bytes,
            ],
        )
    }
    fn sign(&self, role: Role, parts: &[&[u8]]) -> String {
        let mut context = hmac::Context::with_key(&self.role(role).key);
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
    if proof.len() != 64
        || !proof
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let mut tag = [0; 32];
    for (out, pair) in tag.iter_mut().zip(proof.as_bytes().chunks_exact(2)) {
        *out = (char::from(pair[0]).to_digit(16)? * 16 + char::from(pair[1]).to_digit(16)?) as u8;
    }
    Some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(protocol: &PermissionProtocol, nonce: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"generation":protocol.generation,"nonce":nonce,"binding":protocol.binding,"command":{"action":"inspect_proposal","proposal_id":"missing"}})).unwrap()
    }
    fn proof(protocol: &PermissionProtocol, role: Role, bytes: &[u8]) -> String {
        protocol.sign(
            role,
            &[
                b"ciel.permission.request.v1\0",
                role.name().as_bytes(),
                b"\0",
                bytes,
            ],
        )
    }
    #[test]
    fn nonce_budget_is_per_role_never_evicts_and_rejects_signed_duplicate_keys() {
        let protocol = PermissionProtocol::new(
            &"1".repeat(64),
            &"2".repeat(64),
            uuid::Uuid::new_v4().to_string(),
            PermissionBinding {
                owner: "owner".into(),
                agent: "agent".into(),
                deployment: "deployment".into(),
            },
        )
        .unwrap();
        let first = frame(&protocol, &uuid::Uuid::new_v4().to_string());
        protocol
            .accept(
                Role::Native,
                &first,
                &proof(&protocol, Role::Native, &first),
            )
            .unwrap();
        assert!(protocol
            .accept(
                Role::Native,
                &first,
                &proof(&protocol, Role::Native, &first)
            )
            .is_err());
        for _ in 1..4096 {
            let body = frame(&protocol, &uuid::Uuid::new_v4().to_string());
            protocol
                .accept(Role::Native, &body, &proof(&protocol, Role::Native, &body))
                .unwrap();
        }
        let last = frame(&protocol, &uuid::Uuid::new_v4().to_string());
        assert!(protocol
            .accept(Role::Native, &last, &proof(&protocol, Role::Native, &last))
            .is_err());
        assert!(protocol
            .accept(
                Role::Native,
                &first,
                &proof(&protocol, Role::Native, &first)
            )
            .is_err());
        protocol
            .accept(
                Role::Operator,
                &last,
                &proof(&protocol, Role::Operator, &last),
            )
            .unwrap();
        let duplicate = String::from_utf8(frame(&protocol, &uuid::Uuid::new_v4().to_string()))
            .unwrap()
            .replacen("{", "{\"nonce\":\"duplicate\",", 1);
        assert!(protocol
            .accept(
                Role::Operator,
                duplicate.as_bytes(),
                &proof(&protocol, Role::Operator, duplicate.as_bytes())
            )
            .is_err());
    }
}
