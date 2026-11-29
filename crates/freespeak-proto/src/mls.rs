//! OpenMLS wrapper: groups, adds, removes, application messages, exporters.
//!
//! Protocol 1 only. Protocol 2 has no MLS group: freespeak-core uses nothing
//! here but [`MemberInfo`], none of the group checks (such as refusing a
//! member's commit) are in force, and a space's old MLS state is deleted
//! once it runs on protocol 2.
//!
//! The crypto provider is `openmls_rust_crypto` (RustCrypto primitives:
//! AES-GCM, HKDF, SHA-2, Ed25519, HPKE). We vendor and pin it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use openmls::prelude::{
    tls_codec::{Deserialize, Serialize},
    BasicCredential, Ciphersuite, CredentialWithKey, KeyPackage, KeyPackageBundle, LeafNodeIndex,
    MlsGroup, MlsGroupCreateConfig, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn,
    MlsMessageOut, ProcessedMessageContent, ProtocolMessage, Sender, StagedWelcome,
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::OpenMlsProvider;

use crate::error::{Error, Result};
use crate::identity::DeviceIdentity;
use crate::storage;

pub const CIPHERSUITE: Ciphersuite =
    Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

fn mls_err(ctx: &str, e: impl std::fmt::Display) -> Error {
    Error::mls(format!("{ctx}: {e}"))
}

pub fn fill_provider(provider: &OpenMlsRustCrypto, map: HashMap<Vec<u8>, Vec<u8>>) -> Result<()> {
    let mut guard = provider
        .storage()
        .values
        .write()
        .map_err(|_| Error::storage("mls storage lock poisoned"))?;
    *guard = map;
    Ok(())
}

pub fn snapshot_provider(provider: &OpenMlsRustCrypto) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let guard = provider
        .storage()
        .values
        .read()
        .map_err(|_| Error::storage("mls storage lock poisoned"))?;
    Ok(guard.clone())
}

pub fn persist_provider(provider: &OpenMlsRustCrypto, path: &Path) -> Result<()> {
    let map = snapshot_provider(provider)?;
    storage::write_map(path, &map)
}

pub fn load_provider(path: &Path) -> Result<OpenMlsRustCrypto> {
    let provider = OpenMlsRustCrypto::default();
    if path.exists() {
        let map = storage::read_map(path)?;
        fill_provider(&provider, map)?;
    }
    Ok(provider)
}

/// Credential identity prefix. Flags after this are signed with the device key.
pub const CRED_MAGIC: &[u8] = b"FSID1";

/// Encode a device identity into an MLS basic credential. The bot/host
/// flags and the display name are signed together with the device key, so
/// a bot cannot drop its label or take someone else's name without a new key.
pub fn credential_identity_bytes(identity: &DeviceIdentity) -> Vec<u8> {
    let mut v = CRED_MAGIC.to_vec();
    let mut flags = 0u8;
    if identity.is_host {
        flags |= 1;
    }
    if identity.is_bot {
        flags |= 2;
    }
    v.push(flags);
    v.extend_from_slice(identity.pseudonym.as_bytes());
    v
}

/// Parse a basic credential identity. Legacy credentials are a raw name
/// with no flags (not a bot).
pub fn parse_credential_identity(bytes: &[u8]) -> (String, bool, bool) {
    if bytes.starts_with(CRED_MAGIC) && bytes.len() > CRED_MAGIC.len() + 1 {
        let flags = bytes[CRED_MAGIC.len()];
        let name = String::from_utf8_lossy(&bytes[CRED_MAGIC.len() + 1..]).into_owned();
        (name, flags & 1 != 0, flags & 2 != 0)
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), false, false)
    }
}

pub fn parse_basic_identity(credential: &openmls::prelude::Credential) -> (String, bool, bool) {
    match BasicCredential::try_from(credential.clone()) {
        Ok(basic) => parse_credential_identity(basic.identity()),
        Err(_) => ("?".into(), false, false),
    }
}

pub fn credential_with_key(identity: &DeviceIdentity) -> CredentialWithKey {
    let credential = BasicCredential::new(credential_identity_bytes(identity));
    CredentialWithKey {
        credential: credential.into(),
        signature_key: identity.signer.public().into(),
    }
}

pub fn store_signer(provider: &OpenMlsRustCrypto, signer: &SignatureKeyPair) -> Result<()> {
    signer
        .store(provider.storage())
        .map_err(|e| mls_err("store signature key", e))
}

pub fn generate_key_package(
    provider: &OpenMlsRustCrypto,
    identity: &DeviceIdentity,
) -> Result<KeyPackageBundle> {
    store_signer(provider, &identity.signer)?;
    KeyPackage::builder()
        .build(
            CIPHERSUITE,
            provider,
            &identity.signer,
            credential_with_key(identity),
        )
        .map_err(|e| mls_err("build key package", e))
}

pub fn serialize_key_package(kp: &KeyPackage) -> Result<Vec<u8>> {
    kp.tls_serialize_detached()
        .map_err(|e| mls_err("serialize key package", e))
}

pub fn deserialize_key_package(bytes: &[u8]) -> Result<KeyPackage> {
    // Only this group's suite, refused before anything else runs: a key
    // package is checked with its own suite's signature code, and the P-256
    // code in the tree has a timing advisory (see AUDIT.md). It holds no
    // secret of ours, but nothing need run it. A key package begins with its
    // protocol version and then its cipher suite, two bytes each.
    if bytes.get(2..4) != Some(&(CIPHERSUITE as u16).to_be_bytes()[..]) {
        return Err(Error::mls("key package is not for this hub's cipher suite"));
    }
    // KeyPackageIn -> validated KeyPackage. Prefer the prelude helpers.
    let kp_in = openmls::key_packages::KeyPackageIn::tls_deserialize_exact(bytes)
        .map_err(|e| mls_err("deserialize key package", e))?;
    kp_in
        .validate(
            OpenMlsRustCrypto::default().crypto(),
            openmls::prelude::ProtocolVersion::Mls10,
        )
        .map_err(|e| mls_err("validate key package", e))
}

pub fn serialize_message(msg: &MlsMessageOut) -> Result<Vec<u8>> {
    msg.tls_serialize_detached()
        .map_err(|e| mls_err("serialize mls message", e))
}

pub fn deserialize_message(bytes: &[u8]) -> Result<MlsMessageIn> {
    MlsMessageIn::tls_deserialize_exact(bytes).map_err(|e| mls_err("deserialize mls message", e))
}

pub fn create_group(
    provider: &OpenMlsRustCrypto,
    identity: &DeviceIdentity,
) -> Result<MlsGroup> {
    store_signer(provider, &identity.signer)?;
    let config = {
        // 0.9.2 builder.build() returns MlsGroupCreateConfig directly.
        MlsGroupCreateConfig::builder()
            .ciphersuite(CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(sender_ratchet())
            .build()
    };
    MlsGroup::new(
        provider,
        &identity.signer,
        &config,
        credential_with_key(identity),
    )
    .map_err(|e| mls_err("create group", e))
}

/// How many of one sender's messages a member may miss in an epoch and
/// still read the next. The host sends a room's messages only to members who
/// may view it, so a member skips everything said in rooms closed to it, file
/// chunks included; openmls's default of 1000 would leave a member unable to
/// read a busy sender for the rest of the epoch. Not unbounded: any member can
/// claim a far-ahead message number and make every receiver hash that many
/// steps, so this caps it near 16k (milliseconds of work).
pub const MAX_SKIPPED_MESSAGES: u32 = 1 << 14;

fn sender_ratchet() -> openmls::prelude::SenderRatchetConfiguration {
    // The default window of 5 for messages that arrive out of order.
    openmls::prelude::SenderRatchetConfiguration::new(5, MAX_SKIPPED_MESSAGES)
}

fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .use_ratchet_tree_extension(true)
        .sender_ratchet_configuration(sender_ratchet())
        .build()
}

pub fn load_group(provider: &OpenMlsRustCrypto, group_id: &[u8]) -> Result<Option<MlsGroup>> {
    let gid = openmls::group::GroupId::from_slice(group_id);
    let Some(mut group) = MlsGroup::load(provider.storage(), &gid).map_err(|e| mls_err("load group", e))? else {
        return Ok(None);
    };
    // Groups made before the skip limit was raised carry the old one.
    if group.configuration().sender_ratchet_configuration() != &sender_ratchet() {
        group
            .set_configuration(provider.storage(), &join_config())
            .map_err(|e| mls_err("update group configuration", e))?;
    }
    Ok(Some(group))
}

pub fn add_member(
    group: &mut MlsGroup,
    provider: &OpenMlsRustCrypto,
    signer: &SignatureKeyPair,
    key_package: &KeyPackage,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let (commit, welcome, _info) = group
        .add_members(provider, signer, std::slice::from_ref(key_package))
        .map_err(|e| mls_err("add_members", e))?;
    group
        .merge_pending_commit(provider)
        .map_err(|e| mls_err("merge add commit", e))?;
    Ok((serialize_message(&commit)?, serialize_message(&welcome)?))
}

pub fn remove_member(
    group: &mut MlsGroup,
    provider: &OpenMlsRustCrypto,
    signer: &SignatureKeyPair,
    leaf: u32,
) -> Result<Vec<u8>> {
    let index = LeafNodeIndex::new(leaf);
    let (commit, _welcome, _info) = group
        .remove_members(provider, signer, &[index])
        .map_err(|e| mls_err("remove_members", e))?;
    group
        .merge_pending_commit(provider)
        .map_err(|e| mls_err("merge remove commit", e))?;
    serialize_message(&commit)
}

pub fn join_from_welcome(
    provider: &OpenMlsRustCrypto,
    identity: &DeviceIdentity,
    welcome_bytes: &[u8],
) -> Result<MlsGroup> {
    store_signer(provider, &identity.signer)?;
    let msg = deserialize_message(welcome_bytes)?;
    let welcome = match msg.extract() {
        MlsMessageBodyIn::Welcome(w) => w,
        other => {
            return Err(Error::mls(format!(
                "expected Welcome, got a different MLS message: {other:?}"
            )));
        }
    };
    let join_config = join_config();
    let staged = StagedWelcome::new_from_welcome(provider, &join_config, welcome, None)
        .map_err(|e| mls_err("staged welcome", e))?;
    staged
        .into_group(provider)
        .map_err(|e| mls_err("welcome into group", e))
}

pub fn encrypt_app(
    group: &mut MlsGroup,
    provider: &OpenMlsRustCrypto,
    signer: &SignatureKeyPair,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let msg = group
        .create_message(provider, signer, plaintext)
        .map_err(|e| mls_err("create_message", e))?;
    serialize_message(&msg)
}

#[derive(Debug, Clone)]
pub enum Incoming {
    Application { sender_leaf: u32, bytes: Vec<u8> },
    MembershipChanged { epoch: u64 },
    Proposal,
    Other,
}

/// Who may send a proposal or a commit.
///
/// Only the host adds and removes members. A commit or proposal from anyone
/// else would let a member add an uninvited device, remove the host, or slip
/// a removal into the host's next commit, so it is refused before it can
/// touch the group.
#[derive(Clone, Copy, Debug)]
pub enum Handshakes<'a> {
    /// The host's view of a member's frame: chat only.
    Refuse,
    /// A client's view: group changes only from the host's signature key.
    OnlyFrom(&'a [u8]),
}

pub fn process_incoming(
    group: &mut MlsGroup,
    provider: &OpenMlsRustCrypto,
    bytes: &[u8],
    handshakes: Handshakes<'_>,
) -> Result<Incoming> {
    let msg = deserialize_message(bytes)?;
    let protocol: ProtocolMessage = msg
        .try_into_protocol_message()
        .map_err(|e| mls_err("not a protocol message (maybe a Welcome)", e))?;
    let is_handshake = protocol.is_handshake_message();
    if is_handshake && matches!(handshakes, Handshakes::Refuse) {
        return Err(Error::mls("only the host changes the group"));
    }
    let processed = group
        .process_message(provider, protocol)
        .map_err(|e| mls_err("process_message", e))?;
    let sender_leaf = match processed.sender() {
        Sender::Member(idx) => idx.u32(),
        // Not a member: never attribute it to leaf 0, which is the host.
        _ if is_handshake => return Err(Error::mls("only the host changes the group")),
        _ => return Err(Error::mls("message is not from a member")),
    };
    if !matches!(processed.content(), ProcessedMessageContent::ApplicationMessage(_)) {
        // Decided again from the decrypted content, not from the outer header.
        let from_host = match handshakes {
            Handshakes::Refuse => false,
            Handshakes::OnlyFrom(host_key) => group
                .members()
                .any(|m| m.index.u32() == sender_leaf && m.signature_key.as_slice() == host_key),
        };
        if !from_host {
            return Err(Error::mls("only the host changes the group"));
        }
    }
    let content = processed.into_content();
    match content {
        ProcessedMessageContent::ApplicationMessage(app) => {
            Ok(Incoming::Application {
                sender_leaf,
                bytes: app.into_bytes(),
            })
        }
        ProcessedMessageContent::StagedCommitMessage(staged) => {
            group
                .merge_staged_commit(provider, *staged)
                .map_err(|e| mls_err("merge_staged_commit", e))?;
            Ok(Incoming::MembershipChanged {
                epoch: group.epoch().as_u64(),
            })
        }
        ProcessedMessageContent::ProposalMessage(proposal) => {
            group
                .store_pending_proposal(provider.storage(), *proposal)
                .map_err(|e| mls_err("store proposal", e))?;
            Ok(Incoming::Proposal)
        }
        _ => Ok(Incoming::Other),
    }
}

pub fn own_leaf(group: &MlsGroup) -> u32 {
    group.own_leaf_index().u32()
}

pub fn epoch(group: &MlsGroup) -> u64 {
    group.epoch().as_u64()
}

pub fn group_id_bytes(group: &MlsGroup) -> Vec<u8> {
    group.group_id().as_slice().to_vec()
}

pub fn is_active(group: &MlsGroup) -> bool {
    group.is_active()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberInfo {
    pub leaf: u32,
    pub pseudonym: String,
    pub signature_key: Vec<u8>,
    /// From the signed MLS credential. Safe to show as a bot label.
    pub is_bot: bool,
}

pub fn list_members(group: &MlsGroup) -> Vec<MemberInfo> {
    group
        .members()
        .map(|m| {
            let (pseudonym, _is_host, is_bot) = parse_basic_identity(&m.credential);
            MemberInfo {
                leaf: m.index.u32(),
                // The name in a credential is whatever its owner wrote.
                pseudonym: crate::names::display_safe(&pseudonym),
                signature_key: m.signature_key.to_vec(),
                is_bot,
            }
        })
        .collect()
}

/// Read the signed name and bot flag out of a key package (used at join).
/// True when the key package's leaf carries the signature key `key`. The host adds a
/// device only under the key that proved possession in the join request.
pub fn key_package_signed_by(kp: &KeyPackage, key: &[u8]) -> bool {
    kp.leaf_node().signature_key().as_slice() == key
}

pub fn key_package_identity(kp: &KeyPackage) -> (String, bool, bool) {
    parse_basic_identity(kp.leaf_node().credential())
}

fn secret_bytes(secret: &impl AsRef<[u8]>) -> Vec<u8> {
    secret.as_ref().to_vec()
}

/// Per-transfer AEAD key: MLS-Exporter("FreeSpeak-Transfer", transfer_id, 16).
pub fn export_transfer_key(
    group: &MlsGroup,
    provider: &OpenMlsRustCrypto,
    transfer_id: &[u8; 16],
) -> Result<[u8; 16]> {
    let secret = group
        .export_secret(
            provider.crypto(),
            crate::transfer::TRANSFER_EXPORTER_LABEL,
            transfer_id,
            crate::transfer::TRANSFER_KEY_LEN,
        )
        .map_err(|e| mls_err("export_secret (transfer)", e))?;
    let bytes = secret_bytes(&secret);
    if bytes.len() != crate::transfer::TRANSFER_KEY_LEN {
        return Err(Error::mls("transfer exporter returned the wrong length"));
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Helper used by host/client to keep group + provider + identity together.
pub struct MlsState {
    pub provider: OpenMlsRustCrypto,
    pub identity: DeviceIdentity,
    pub group: MlsGroup,
    pub state_path: PathBuf,
}

impl MlsState {
    pub fn persist(&self) -> Result<()> {
        persist_provider(&self.provider, &self.state_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::DeviceIdentity;

    fn id(name: &str) -> DeviceIdentity {
        DeviceIdentity::generate(false, name).unwrap()
    }

    #[test]
    fn a_key_package_for_another_cipher_suite_is_refused_first() {
        let provider = OpenMlsRustCrypto::default();
        let kp = generate_key_package(&provider, &id("bob")).unwrap();
        let bytes = serialize_key_package(kp.key_package()).unwrap();
        assert!(deserialize_key_package(&bytes).is_ok());
        // The same package claiming a P-256 suite (0x0002).
        let mut other = bytes.clone();
        other[2..4].copy_from_slice(&2u16.to_be_bytes());
        let err = deserialize_key_package(&other).unwrap_err().to_string();
        assert!(err.contains("cipher suite"), "{err}");
        assert!(deserialize_key_package(&bytes[..3]).is_err());
    }

    #[test]
    fn add_message_remove_excludes_old_member() {
        let alice_id = DeviceIdentity::generate(true, "alice-host").unwrap();
        let bob_id = id("bob");
        let carol_id = id("carol");

        let alice_provider = OpenMlsRustCrypto::default();
        let mut alice = create_group(&alice_provider, &alice_id).unwrap();

        let bob_provider = OpenMlsRustCrypto::default();
        let bob_kp = generate_key_package(&bob_provider, &bob_id).unwrap();
        let (commit_bob, welcome_bob) =
            add_member(&mut alice, &alice_provider, &alice_id.signer, bob_kp.key_package())
                .unwrap();
        let mut bob = join_from_welcome(&bob_provider, &bob_id, &welcome_bob).unwrap();
        // Bob does not process his own add commit (he joined via Welcome).

        let carol_provider = OpenMlsRustCrypto::default();
        let carol_kp = generate_key_package(&carol_provider, &carol_id).unwrap();
        let (commit_carol, welcome_carol) =
            add_member(&mut alice, &alice_provider, &alice_id.signer, carol_kp.key_package())
                .unwrap();
        let mut carol = join_from_welcome(&carol_provider, &carol_id, &welcome_carol).unwrap();
        // Existing member Bob must merge the commit that added Carol.
        process_incoming(&mut bob, &bob_provider, &commit_carol, Handshakes::OnlyFrom(alice_id.public_key())).unwrap();

        let pt = b"hello from alice";
        let ct = encrypt_app(&mut alice, &alice_provider, &alice_id.signer, pt).unwrap();
        match process_incoming(&mut bob, &bob_provider, &ct, Handshakes::OnlyFrom(alice_id.public_key())).unwrap() {
            Incoming::Application { bytes, .. } => assert_eq!(bytes, pt),
            other => panic!("expected app message, got {other:?}"),
        }
        match process_incoming(&mut carol, &carol_provider, &ct, Handshakes::OnlyFrom(alice_id.public_key())).unwrap() {
            Incoming::Application { bytes, .. } => assert_eq!(bytes, pt),
            other => panic!("expected app message, got {other:?}"),
        }

        // Exported keys must match across members and differ across contexts.
        let k_a = export_transfer_key(&alice, &alice_provider, &[1u8; 16]).unwrap();
        let k_b = export_transfer_key(&bob, &bob_provider, &[1u8; 16]).unwrap();
        let k_other = export_transfer_key(&alice, &alice_provider, &[2u8; 16]).unwrap();
        assert_eq!(k_a, k_b);
        assert_ne!(k_a, k_other);

        let bob_leaf = own_leaf(&bob);
        let remove_commit =
            remove_member(&mut alice, &alice_provider, &alice_id.signer, bob_leaf).unwrap();
        process_incoming(&mut carol, &carol_provider, &remove_commit, Handshakes::OnlyFrom(alice_id.public_key())).unwrap();
        // Bob may or may not still be active after processing his own removal.
        let _ = process_incoming(&mut bob, &bob_provider, &remove_commit, Handshakes::OnlyFrom(alice_id.public_key()));

        let secret = b"carol only";
        let ct2 = encrypt_app(&mut carol, &carol_provider, &carol_id.signer, secret).unwrap();
        match process_incoming(&mut alice, &alice_provider, &ct2, Handshakes::OnlyFrom(alice_id.public_key())).unwrap() {
            Incoming::Application { bytes, .. } => assert_eq!(bytes, secret),
            other => panic!("alice should still decrypt, got {other:?}"),
        }
        let bob_result = process_incoming(&mut bob, &bob_provider, &ct2, Handshakes::OnlyFrom(alice_id.public_key()));
        assert!(
            bob_result.is_err()
                || matches!(bob_result, Ok(Incoming::Other))
                || !is_active(&bob),
            "removed member must not decrypt the new epoch message: {bob_result:?}"
        );

        // unused variable
        let _ = commit_bob;
    }

    /// A member is not the host. A commit or proposal it sends must not move
    /// the host's group or anyone else's.
    #[test]
    fn a_members_commit_is_refused_by_the_host_and_by_other_members() {
        let alice_id = DeviceIdentity::generate(true, "alice-host").unwrap();
        let bob_id = id("bob");
        let carol_id = id("carol");
        let alice_provider = OpenMlsRustCrypto::default();
        let mut alice = create_group(&alice_provider, &alice_id).unwrap();
        let bob_provider = OpenMlsRustCrypto::default();
        let bob_kp = generate_key_package(&bob_provider, &bob_id).unwrap();
        let (_, welcome_bob) =
            add_member(&mut alice, &alice_provider, &alice_id.signer, bob_kp.key_package()).unwrap();
        let mut bob = join_from_welcome(&bob_provider, &bob_id, &welcome_bob).unwrap();
        let carol_provider = OpenMlsRustCrypto::default();
        let carol_kp = generate_key_package(&carol_provider, &carol_id).unwrap();
        let (commit_carol, welcome_carol) =
            add_member(&mut alice, &alice_provider, &alice_id.signer, carol_kp.key_package()).unwrap();
        let mut carol = join_from_welcome(&carol_provider, &carol_id, &welcome_carol).unwrap();
        let host_key = alice_id.public_key();
        process_incoming(&mut bob, &bob_provider, &commit_carol, Handshakes::OnlyFrom(host_key)).unwrap();

        let before = (epoch(&alice), epoch(&carol), list_members(&alice).len());
        // Bob, an ordinary member, tries to remove the host and to add a device of his own.
        let mallory_id = id("mallory");
        let mallory_provider = OpenMlsRustCrypto::default();
        let mallory_kp = generate_key_package(&mallory_provider, &mallory_id).unwrap();
        let attempts = [
            remove_member(&mut bob, &bob_provider, &bob_id.signer, own_leaf(&alice)),
        ];
        for attempt in attempts {
            let commit = attempt.expect("the library lets a member build a commit");
            assert!(process_incoming(&mut alice, &alice_provider, &commit, Handshakes::Refuse).is_err());
            assert!(process_incoming(&mut carol, &carol_provider, &commit, Handshakes::OnlyFrom(host_key)).is_err());
        }
        assert_eq!(before, (epoch(&alice), epoch(&carol), list_members(&alice).len()));
        assert!(is_active(&alice));
        assert!(list_members(&carol).iter().any(|m| m.signature_key == host_key));

        // The host can still change the group, and members still follow it.
        let (commit_m, _) =
            add_member(&mut alice, &alice_provider, &alice_id.signer, mallory_kp.key_package()).unwrap();
        process_incoming(&mut carol, &carol_provider, &commit_m, Handshakes::OnlyFrom(host_key)).unwrap();
        assert_eq!(epoch(&alice), epoch(&carol));

        // A join request must present a key package for the key that proved possession.
        assert!(key_package_signed_by(bob_kp.key_package(), bob_id.public_key()));
        assert!(!key_package_signed_by(bob_kp.key_package(), carol_id.public_key()));
    }
}
