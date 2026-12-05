//! Primitivas criptográficas que friendzz añade sobre el TLS de iroh.
//!
//! Todo lo post-cuántico es *híbrido*: se combina un algoritmo clásico con
//! uno resistente a ordenadores cuánticos, de modo que el resultado sigue
//! siendo seguro mientras uno de los dos lo sea.
//!
//! - Acuerdo de claves: X25519 + ML-KEM-768 (FIPS 203).
//! - Firmas: Ed25519 (en `event.rs`) + ML-DSA-65 (FIPS 204).
//! - Cifrado: XChaCha20-Poly1305.
//!
//! Aquí no hay algoritmos propios: solo se combinan los de las bibliotecas
//! de RustCrypto y dalek.

use chacha20poly1305::{
    XChaCha20Poly1305,
    aead::{Aead, KeyInit, Payload},
};
use ml_dsa::{MlDsa65, signature::Keypair};
use ml_kem::{
    MlKem768,
    kem::{Decapsulate, Encapsulate, FromSeed, KeyExport, TryKeyInit},
};
use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};
use zeroize::Zeroizing;

pub type Key = [u8; 32];

const X_LEN: usize = 32;
const MLKEM_SEED_LEN: usize = 64;
const MLKEM_EK_LEN: usize = 1184;
const MLKEM_CT_LEN: usize = 1088;

pub const KEM_SECRET_LEN: usize = X_LEN + MLKEM_SEED_LEN;
pub const KEM_PUBLIC_LEN: usize = X_LEN + MLKEM_EK_LEN;
pub const KEM_CT_LEN: usize = X_LEN + MLKEM_CT_LEN;

#[cfg(test)]
pub const PQ_PUBLIC_LEN: usize = 1952;
#[cfg(test)]
pub const PQ_SIG_LEN: usize = 3309;

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

const KEM_CONTEXT: &str = "friendzz 2026-12 acuerdo híbrido X25519+ML-KEM-768 v1";
const PQ_SIG_CONTEXT: &[u8] = b"friendzz-v1";

pub fn random<const N: usize>() -> [u8; N] {
    rand::random()
}

/// Deriva una clave de 32 bytes a partir de otra y una etiqueta.
pub fn derive(context: &str, material: &[u8]) -> Key {
    blake3::derive_key(context, material)
}

// ── Acuerdo de claves híbrido ───────────────────────────────────────────

/// Genera un par de claves para recibir secretos: `(secreta, pública)`.
pub fn kem_generate() -> (Zeroizing<Vec<u8>>, Vec<u8>) {
    let mut secret = Zeroizing::new(Vec::with_capacity(KEM_SECRET_LEN));
    secret.extend_from_slice(&random::<X_LEN>());
    secret.extend_from_slice(&random::<MLKEM_SEED_LEN>());
    let public = kem_public(&secret).expect("clave recién generada");
    (secret, public)
}

/// Clave pública que corresponde a una secreta.
pub fn kem_public(secret: &[u8]) -> Option<Vec<u8>> {
    let (x, seed) = split_secret(secret)?;
    let (_, ek) = MlKem768::from_seed(&seed.into());
    let mut public = Vec::with_capacity(KEM_PUBLIC_LEN);
    public.extend_from_slice(XPublic::from(&x).as_bytes());
    public.extend_from_slice(&ek.to_bytes());
    Some(public)
}

/// Crea un secreto que solo el dueño de `public` puede recuperar. Devuelve
/// lo que hay que enviarle y la clave acordada. `context` ata la clave al
/// uso concreto y debe ser igual en los dos lados.
pub fn kem_encap(public: &[u8], context: &[u8]) -> Option<(Vec<u8>, Key)> {
    if public.len() != KEM_PUBLIC_LEN {
        return None;
    }
    let (x_pub, ek_bytes) = public.split_at(X_LEN);
    let their_x = XPublic::from(<[u8; X_LEN]>::try_from(x_pub).ok()?);
    let ek = ml_kem::EncapsulationKey::<MlKem768>::new_from_slice(ek_bytes).ok()?;

    let eph = XSecret::from(random::<X_LEN>());
    let x_shared = eph.diffie_hellman(&their_x);
    if !x_shared.was_contributory() {
        return None;
    }
    let (m_ct, m_shared) = ek.encapsulate();

    let mut ct = Vec::with_capacity(KEM_CT_LEN);
    ct.extend_from_slice(XPublic::from(&eph).as_bytes());
    ct.extend_from_slice(&m_ct);
    let key = combine(x_shared.as_bytes(), &m_shared, &ct, public, context);
    Some((ct, key))
}

/// Recupera la clave acordada a partir de lo que envió `kem_encap`.
pub fn kem_decap(secret: &[u8], ct: &[u8], context: &[u8]) -> Option<Key> {
    if ct.len() != KEM_CT_LEN {
        return None;
    }
    let (x, seed) = split_secret(secret)?;
    let (dk, _) = MlKem768::from_seed(&seed.into());
    let (x_eph, m_ct) = ct.split_at(X_LEN);
    let x_shared = x.diffie_hellman(&XPublic::from(<[u8; X_LEN]>::try_from(x_eph).ok()?));
    if !x_shared.was_contributory() {
        return None;
    }
    let m_shared = dk.decapsulate_slice(m_ct).ok()?;
    let public = kem_public(secret)?;
    Some(combine(
        x_shared.as_bytes(),
        &m_shared,
        ct,
        &public,
        context,
    ))
}

fn split_secret(secret: &[u8]) -> Option<(XSecret, [u8; MLKEM_SEED_LEN])> {
    if secret.len() != KEM_SECRET_LEN {
        return None;
    }
    let (x, seed) = secret.split_at(X_LEN);
    Some((
        XSecret::from(<[u8; X_LEN]>::try_from(x).ok()?),
        seed.try_into().ok()?,
    ))
}

/// Mezcla los dos secretos con todo lo intercambiado, de forma que la clave
/// final depende de ambos algoritmos y de la conversación concreta.
fn combine(x_shared: &[u8], m_shared: &[u8], ct: &[u8], public: &[u8], context: &[u8]) -> Key {
    let mut h = blake3::Hasher::new_derive_key(KEM_CONTEXT);
    for part in [x_shared, m_shared, ct, public, context] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    *h.finalize().as_bytes()
}

// ── Cifrado autenticado ─────────────────────────────────────────────────

/// Cifra con un nonce aleatorio, que va delante del resultado.
pub fn seal(key: &Key, aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let nonce = random::<NONCE_LEN>();
    let mut out = nonce.to_vec();
    out.extend(encrypt(key, &nonce, aad, plain));
    out
}

pub fn open(key: &Key, aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return None;
    }
    let (nonce, ct) = sealed.split_at(NONCE_LEN);
    decrypt(key, nonce.try_into().ok()?, aad, ct)
}

fn encrypt(key: &Key, nonce: &[u8; NONCE_LEN], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(nonce.into(), Payload { msg: plain, aad })
        .expect("cifrar")
}

fn decrypt(key: &Key, nonce: &[u8; NONCE_LEN], aad: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), Payload { msg: ct, aad })
        .ok()
}

/// Nonce de un bloque de archivo: su posición. La clave es de un solo
/// archivo, así que nunca se repite.
fn block_nonce(index: u64) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[..8].copy_from_slice(&index.to_le_bytes());
    nonce
}

/// Cifra un bloque de un archivo, atado a su posición y a si es el último.
pub fn seal_block(key: &Key, index: u64, last: bool, plain: &[u8]) -> Vec<u8> {
    encrypt(key, &block_nonce(index), &[last as u8], plain)
}

pub fn open_block(key: &Key, index: u64, last: bool, sealed: &[u8]) -> Option<Vec<u8>> {
    decrypt(key, &block_nonce(index), &[last as u8], sealed)
}

/// Cifra un paquete suelto (voz) con su número, que va delante en claro y
/// no se repite nunca con la misma clave.
pub fn seal_datagram(key: &Key, counter: u64, plain: &[u8]) -> Vec<u8> {
    let mut out = counter.to_le_bytes().to_vec();
    out.extend(encrypt(key, &block_nonce(counter), b"voz", plain));
    out
}

pub fn open_datagram(key: &Key, data: &[u8]) -> Option<Vec<u8>> {
    let (counter, sealed) = data.split_first_chunk::<8>()?;
    decrypt(
        key,
        &block_nonce(u64::from_le_bytes(*counter)),
        b"voz",
        sealed,
    )
}

/// Un sentido de un canal cifrado: cada trama usa el siguiente número, así
/// que no se pueden repetir, reordenar ni omitir tramas sin que se note.
pub struct Stream {
    key: Zeroizing<Key>,
    counter: u64,
}

impl Stream {
    pub fn new(key: Key) -> Self {
        Stream {
            key: Zeroizing::new(key),
            counter: 0,
        }
    }

    fn next_nonce(&mut self) -> [u8; NONCE_LEN] {
        let mut nonce = [0u8; NONCE_LEN];
        nonce[..8].copy_from_slice(&self.counter.to_le_bytes());
        self.counter += 1;
        nonce
    }

    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let nonce = self.next_nonce();
        encrypt(&self.key, &nonce, &[], plain)
    }

    pub fn open(&mut self, ct: &[u8]) -> Option<Vec<u8>> {
        let nonce = self.next_nonce();
        decrypt(&self.key, &nonce, &[], ct)
    }
}

// ── Firmas post-cuánticas ───────────────────────────────────────────────

/// Clave de firma ML-DSA-65, ya expandida para firmar muchas veces.
pub struct PqSigner {
    key: ml_dsa::SigningKey<MlDsa65>,
    public: Vec<u8>,
}

impl PqSigner {
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let key = ml_dsa::SigningKey::<MlDsa65>::from_seed(&(*seed).into());
        let public = key.verifying_key().encode().to_vec();
        PqSigner { key, public }
    }

    pub fn public(&self) -> &[u8] {
        &self.public
    }

    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.key
            .expanded_key()
            .sign_deterministic(msg, PQ_SIG_CONTEXT)
            .expect("contexto de firma válido")
            .encode()
            .to_vec()
    }
}

pub fn pq_verify(public: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(public) = ml_dsa::EncodedVerifyingKey::<MlDsa65>::try_from(public) else {
        return false;
    };
    let Ok(sig) = ml_dsa::Signature::<MlDsa65>::try_from(sig) else {
        return false;
    };
    ml_dsa::VerifyingKey::<MlDsa65>::decode(&public).verify_with_context(msg, PQ_SIG_CONTEXT, &sig)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acuerdo_hibrido() {
        let (secret, public) = kem_generate();
        assert_eq!(secret.len(), KEM_SECRET_LEN);
        assert_eq!(public.len(), KEM_PUBLIC_LEN);

        let (ct, key) = kem_encap(&public, b"uso").unwrap();
        assert_eq!(ct.len(), KEM_CT_LEN);
        assert_eq!(kem_decap(&secret, &ct, b"uso"), Some(key));

        // Otro contexto, otro destinatario o un envío alterado dan otra clave.
        assert_ne!(kem_decap(&secret, &ct, b"otro"), Some(key));
        let (other, _) = kem_generate();
        assert_ne!(kem_decap(&other, &ct, b"uso"), Some(key));
        for i in [0, 40, KEM_CT_LEN - 1] {
            let mut bad = ct.clone();
            bad[i] ^= 1;
            assert_ne!(kem_decap(&secret, &bad, b"uso"), Some(key));
        }
        assert!(kem_encap(&public[1..], b"uso").is_none());
    }

    #[test]
    fn cifrado_autenticado() {
        let key = random();
        let sealed = seal(&key, b"datos", b"hola");
        assert_eq!(open(&key, b"datos", &sealed).as_deref(), Some(&b"hola"[..]));
        assert!(open(&key, b"otros", &sealed).is_none());
        assert!(open(&random(), b"datos", &sealed).is_none());
        let mut bad = sealed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(open(&key, b"datos", &bad).is_none());

        let (mut tx, mut rx) = (Stream::new(key), Stream::new(key));
        let (a, b) = (tx.seal(b"uno"), tx.seal(b"dos"));
        assert_eq!(rx.open(&a).as_deref(), Some(&b"uno"[..]));
        // Repetir una trama o saltarse el orden se detecta.
        assert!(rx.open(&a).is_none());
        let mut rx = Stream::new(key);
        assert!(rx.open(&b).is_none());
    }

    #[test]
    fn firma_post_cuantica() {
        let signer = PqSigner::from_seed(&random());
        assert_eq!(signer.public().len(), PQ_PUBLIC_LEN);
        let sig = signer.sign(b"mensaje");
        assert_eq!(sig.len(), PQ_SIG_LEN);
        assert!(pq_verify(signer.public(), b"mensaje", &sig));
        assert!(!pq_verify(signer.public(), b"otro", &sig));
        let other = PqSigner::from_seed(&random());
        assert!(!pq_verify(other.public(), b"mensaje", &sig));
        assert!(!pq_verify(signer.public(), b"mensaje", &sig[1..]));
    }
}
