//! Optional two-party, memory-only MLS sessions for the UMI one-ID transport.
//! Supply authenticated peer pins separately. The UMI switch is not a key authority.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use openmls::prelude::tls_codec::{Deserialize as _, Serialize as _};
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use umi_sdk::one_id::{Inbox, Message, Submission};

const SUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
const PACKAGE: &str = "umi.mls1.k.";
const WELCOME: &str = "umi.mls1.w.";
const DATA: &str = "umi.mls1.d.";
#[derive(Debug, PartialEq)]
pub enum Error {
    Identity,
    Format,
    Protocol,
    Size,
    Gateway(umi_sdk::Failure),
}
type Result<T> = std::result::Result<T, Error>;
fn mls<T, E>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|_| Error::Protocol)
}
fn unpack(body: &str, kind: &str) -> Result<Vec<u8>> {
    if body.len() > 4096 {
        return Err(Error::Size);
    }
    B64.decode(body.strip_prefix(kind).ok_or(Error::Format)?)
        .map_err(|_| Error::Format)
}
/// Verify this association independently before using it as a trusted pin.
#[derive(Clone, PartialEq, Eq)]
pub struct Pin {
    pub handle: String,
    pub public_key: Vec<u8>,
}
impl Pin {
    fn matches(&self, c: &Credential, k: &[u8]) -> bool {
        c.credential_type() == CredentialType::Basic
            && c.serialized_content() == self.handle.as_bytes()
            && self.public_key == k
    }
}
/// Retain this exact packet when retrying an uncertain submission.
pub struct Packet {
    to: String,
    body: String,
    event: String,
}
impl Packet {
    fn encode(to: &str, prefix: &str, payload: Vec<u8>) -> Result<Self> {
        let body = format!("{prefix}{}", B64.encode(payload));
        if body.len() > 4096 {
            return Err(Error::Size);
        }
        Ok(Self {
            to: to.into(),
            body,
            event: uuid::Uuid::new_v4().to_string(),
        })
    }
    pub fn wire(&self) -> &str {
        &self.body
    }
    pub async fn submit(&self, inbox: &Inbox) -> Result<Submission> {
        inbox
            .send_with_id(&self.to, &self.body, &self.event)
            .await
            .map_err(Error::Gateway)
    }
}
pub struct Device {
    provider: OpenMlsRustCrypto,
    signer: SignatureKeyPair,
    handle: String,
}
pub struct Awaiting {
    device: Device,
    peer: Pin,
}
pub struct Session {
    device: Device,
    peer: Pin,
    group: MlsGroup,
}
impl Device {
    pub fn new(handle: &str) -> Result<Self> {
        let s = handle.strip_suffix("@umi").ok_or(Error::Identity)?;
        if !(3..=32).contains(&s.len())
            || !s.as_bytes()[0].is_ascii_lowercase()
            || !s
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        {
            return Err(Error::Identity);
        }
        let provider = OpenMlsRustCrypto::default();
        let signer = mls(SignatureKeyPair::new(SUITE.signature_algorithm()))?;
        mls(signer.store(provider.storage()))?;
        Ok(Self {
            provider,
            signer,
            handle: handle.into(),
        })
    }
    pub fn pin(&self) -> Pin {
        Pin {
            handle: self.handle.clone(),
            public_key: self.signer.public().to_vec(),
        }
    }
    fn credential(&self) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(self.handle.as_bytes().to_vec()).into(),
            signature_key: self.signer.public().into(),
        }
    }
    fn check(&self, peer: &Pin) -> Result<()> {
        if peer.handle == self.handle
            || peer.public_key.len() != 32
            || peer.public_key == self.signer.public()
        {
            return Err(Error::Identity);
        }
        Ok(())
    }
    pub fn offer(self, peer: Pin) -> Result<(Awaiting, Packet)> {
        self.check(&peer)?;
        let bundle = mls(KeyPackage::builder().build(
            SUITE,
            &self.provider,
            &self.signer,
            self.credential(),
        ))?;
        let packet = Packet::encode(
            &peer.handle,
            PACKAGE,
            mls(bundle.key_package().tls_serialize_detached())?,
        )?;
        Ok((Awaiting { device: self, peer }, packet))
    }
    pub fn invite(self, peer: Pin, message: &Message) -> Result<(Session, Packet)> {
        self.check(&peer)?;
        if message.from != peer.handle {
            return Err(Error::Identity);
        }
        let input = mls(KeyPackageIn::tls_deserialize_exact(unpack(
            &message.text,
            PACKAGE,
        )?))?;
        let kp = mls(input.validate(self.provider.crypto(), ProtocolVersion::Mls10))?;
        if kp.ciphersuite() != SUITE
            || !peer.matches(
                kp.leaf_node().credential(),
                kp.leaf_node().signature_key().as_slice(),
            )
        {
            return Err(Error::Identity);
        }
        let cfg = MlsGroupCreateConfig::builder()
            .ciphersuite(SUITE)
            .use_ratchet_tree_extension(true)
            .build();
        let mut group = mls(MlsGroup::new(
            &self.provider,
            &self.signer,
            &cfg,
            self.credential(),
        ))?;
        let (_, welcome, _) = mls(group.add_members(&self.provider, &self.signer, &[kp]))?;
        mls(group.merge_pending_commit(&self.provider))?;
        let packet = Packet::encode(
            &peer.handle,
            WELCOME,
            mls(welcome.tls_serialize_detached())?,
        )?;
        Ok((
            Session {
                device: self,
                peer,
                group,
            },
            packet,
        ))
    }
}
impl Awaiting {
    pub fn join(self, message: &Message) -> Result<Session> {
        if message.from != self.peer.handle {
            return Err(Error::Identity);
        }
        let input = mls(MlsMessageIn::tls_deserialize_exact(unpack(
            &message.text,
            WELCOME,
        )?))?;
        let MlsMessageBodyIn::Welcome(welcome) = input.extract() else {
            return Err(Error::Format);
        };
        let p = &self.device.provider;
        let staged = mls(StagedWelcome::new_from_welcome(
            p,
            &MlsGroupJoinConfig::default(),
            welcome,
            None,
        ))?;
        let sender = mls(staged.welcome_sender())?;
        if !self
            .peer
            .matches(sender.credential(), sender.signature_key().as_slice())
            || staged.members().count() != 2
            || !staged
                .members()
                .any(|m| self.device.pin().matches(&m.credential, &m.signature_key))
        {
            return Err(Error::Identity);
        }
        let group = mls(staged.into_group(p))?;
        Ok(Session {
            device: self.device,
            peer: self.peer,
            group,
        })
    }
}
impl Session {
    pub fn seal(&mut self, text: &str) -> Result<Packet> {
        if text.trim().is_empty() || text.len() > 2048 {
            return Err(Error::Size);
        }
        let m = mls(self.group.create_message(
            &self.device.provider,
            &self.device.signer,
            text.as_bytes(),
        ))?;
        Packet::encode(&self.peer.handle, DATA, mls(m.tls_serialize_detached())?)
    }
    pub fn open(&mut self, message: &Message) -> Result<String> {
        if message.from != self.peer.handle {
            return Err(Error::Identity);
        }
        let input = mls(MlsMessageIn::tls_deserialize_exact(unpack(
            &message.text,
            DATA,
        )?))?;
        if input.wire_format() != WireFormat::PrivateMessage {
            return Err(Error::Format);
        }
        let protocol = mls(input.try_into_protocol_message())?;
        if protocol.content_type() != ContentType::Application {
            return Err(Error::Format);
        }
        let msg = mls(self.group.process_message(&self.device.provider, protocol))?;
        if msg.credential().serialized_content() != self.peer.handle.as_bytes() {
            return Err(Error::Identity);
        }
        let ProcessedMessageContent::ApplicationMessage(m) = msg.into_content() else {
            return Err(Error::Format);
        };
        String::from_utf8(m.into_bytes()).map_err(|_| Error::Format)
    }
}
