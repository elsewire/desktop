use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ring::{
    digest,
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING as ALG, EcdsaKeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

const KEY_ERROR: &str = "Could not use the local device key.";

// Stored inside the encrypted record. Never present one account's device to
// another server, instance or email address.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Device {
    scope: Vec<u8>,
    key: Vec<u8>,
}

impl Drop for Device {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl Device {
    pub fn prepare(
        previous: Option<&Self>,
        origin: &str,
        instance: &str,
        email: &str,
    ) -> Result<Self, String> {
        let mut hash = digest::Context::new(&digest::SHA256);
        for part in [origin, instance, &email.to_ascii_lowercase()] {
            hash.update(&(part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        let scope = hash.finish().as_ref().to_vec();
        if let Some(device) = previous.filter(|d| d.scope == scope) {
            return Ok(device.clone());
        }
        let key =
            EcdsaKeyPair::generate_pkcs8(&ALG, &SystemRandom::new()).map_err(|_| KEY_ERROR)?;
        Ok(Self {
            scope,
            key: key.as_ref().to_vec(),
        })
    }

    fn signer(&self) -> Result<EcdsaKeyPair, String> {
        EcdsaKeyPair::from_pkcs8(&ALG, &self.key, &SystemRandom::new())
            .map_err(|_| KEY_ERROR.into())
    }

    pub fn public_key(&self) -> Result<String, String> {
        Ok(B64.encode(self.signer()?.public_key()))
    }

    pub fn sign(&self, encoded: &str) -> Result<String, String> {
        let transcript = B64
            .decode(encoded)
            .map_err(|_| "Invalid device challenge.")?;
        let proof = self
            .signer()?
            .sign(&SystemRandom::new(), &transcript)
            .map_err(|_| KEY_ERROR)?;
        Ok(B64.encode(proof.as_ref()))
    }
}
