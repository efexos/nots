//! Persisted credentials and session metadata shared by client clones.

use persistx::{CodecError, Decoder, Encoder, PersistCodec};

/// Serializable client session state persisted between runs via `persistx`.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct SessionState {
    /// Reconstructed bearer token sent in the `Authorization: Salter <token>` header.
    pub(crate) access_token: String,
    /// Reconstructed refresh token used to renew expired access tokens.
    pub(crate) refresh_token: String,
    /// Salts returned by the most recent authentication or refresh response.
    pub(crate) salts: [i32; 5],
    /// Salts from the initial proof response, used in POST body verification codes.
    pub(crate) proof_salts: [i32; 5],
    /// Server-reported timestamp from the last authentication/refresh response.
    pub(crate) timestamp: u64,
    /// Display flag returned by the authentication endpoint.
    pub(crate) is_display_active: bool,
    /// Optional popup document identifier returned by the authentication endpoint.
    pub(crate) popup_doc_for: Option<String>,
    /// Persisted browser `User-Agent` header value generated once per state file.
    pub(crate) agent: String,
    /// Market-open status identifier used as the lookup index into `POST_CODE_SEEDS`.
    pub(crate) verification_seed_index: usize,
}

impl PersistCodec for SessionState {
    fn encode(&self, encoder: &mut Encoder) {
        encoder.write(&self.access_token);
        encoder.write(&self.refresh_token);
        for s in self.salts {
            encoder.write(&s);
        }
        for s in self.proof_salts {
            encoder.write(&s);
        }
        encoder.write(&self.timestamp);
        encoder.write(&self.is_display_active);
        encoder.write(&self.popup_doc_for);
        encoder.write(&self.agent);
        encoder.write(&self.verification_seed_index);
    }

    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, CodecError> {
        let access_token = decoder.read()?;
        let refresh_token = decoder.read()?;
        let salts = [
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
        ];
        let proof_salts = [
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
            decoder.read()?,
        ];
        let timestamp = decoder.read()?;
        let is_display_active = decoder.read()?;
        let popup_doc_for = decoder.read()?;
        let agent = decoder.read()?;
        let verification_seed_index = decoder.read()?;

        Ok(Self {
            access_token,
            refresh_token,
            salts,
            proof_salts,
            timestamp,
            is_display_active,
            popup_doc_for,
            agent,
            verification_seed_index,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_state_codec_round_trip() {
        let state = SessionState {
            access_token: "acc".to_owned(),
            refresh_token: "ref".to_owned(),
            salts: [1, -2, 3, -4, 5],
            proof_salts: [10, 20, 30, 40, 50],
            timestamp: 1_700_000_000,
            is_display_active: true,
            popup_doc_for: Some("doc".to_owned()),
            agent: "Mozilla/5.0".to_owned(),
            verification_seed_index: 42,
        };
        let mut enc = Encoder::new();
        state.encode(&mut enc);
        let mut dec = Decoder::new(enc.as_bytes());
        let decoded = SessionState::decode(&mut dec).unwrap();
        dec.finish().unwrap();
        assert_eq!(decoded, state);
    }
}
