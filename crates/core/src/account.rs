//! Cuenta y dispositivos: las declaraciones firmadas que dicen qué equipos
//! son de una persona.
//!
//! Manda la clave **principal** de la persona, que sale de sus 12 palabras y
//! no firma nada más. Cada equipo tiene su propia clave. Hay tres
//! declaraciones, que se acumulan y nunca se corrigen:
//!
//! - `Root`: «mi principal es esta». La firman la persona, con la clave que
//!   le da nombre, y la principal. Vale la primera que se conoce. Una cuenta
//!   puede llamarse como su principal: entonces basta una firma, y ninguno
//!   de sus equipos es el primero.
//! - `Device`: «este equipo es mío». La firman la principal y el propio
//!   equipo: sin la firma del equipo, cualquiera podría apropiarse de los
//!   mensajes de otro certificando su clave.
//! - `Revoke`: «este equipo ya no es mío», con hasta qué evento vale lo que
//!   escribió en un registro. La firma la principal, gana siempre y es
//!   definitiva.
//!
//! Todo va firmado dos veces, con Ed25519 y con ML-DSA-65, como los eventos.

use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    crypto::{self, PqSigner},
    event::{AuthorId, By, DeviceId, Id32, pq_pin},
};

const CLAIM_DOMAIN: &[u8] = b"friendzz-account-v1";
const CARD_DOMAIN: &[u8] = b"friendzz-card-v1";
const ACT_DOMAIN: &[u8] = b"friendzz-server-act-v1";
/// Declaraciones por mensaje: cada una ocupa unos 10 KB.
pub const CLAIMS_BATCH: usize = 32;
/// Equipos que se recuerdan de una persona. Es un freno a quien quiera
/// llenar el disco de otros, no el límite que se ofrece a la gente.
pub const MAX_DEVICES: usize = 64;
/// Declaraciones que se guardan de una persona, por lo mismo.
pub const MAX_CLAIMS: usize = 4096;
/// Las que se admiten de alguien con quien tengo algo que ver aunque quien me
/// las cuenta haya agotado su cupo: si no, un miembro podría gastarlo para que
/// no me llegara la baja de otro. Llegan para su principal y los certificados
/// de varios equipos; con eso, sus bajas ya no tienen tope. Son pocas porque
/// los miembros también se pueden inventar.
pub const PERSON_CLAIMS: usize = 16;
/// Principales distintas que se recuerdan de una persona; solo vale una.
pub const MAX_ROOTS: usize = 4;
/// Las que se guardan, entre todas, de gente sin relación conmigo.
pub const STRANGER_CLAIMS: usize = 512;
/// Y las de cada uno de ellos.
pub const STRANGER_EACH: usize = 64;
/// Las que se guardan por haberlas contado una misma persona, hablen de
/// quien hablen: inventarse miembros de un servidor no cuesta nada.
pub const SENDER_CLAIMS: usize = 4096;

/// Los tipos nuevos se añaden al final y los que hay no cambian.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Claim {
    Root {
        person: Id32,
        /// Clave ML-DSA-65 de la persona, la de su perfil.
        person_pq: Vec<u8>,
        root: Id32,
        root_pq: Vec<u8>,
        /// Dirección de red que también sale de las palabras: ahí se anuncia
        /// un equipo recién añadido, que aún no conoce a nadie.
        rendezvous: Id32,
        /// La tarjeta de la persona, para sus códigos: ver `card_message`.
        /// Solo la puede firmar su primer equipo, que un día puede no estar.
        card: Vec<u8>,
    },
    Device {
        person: Id32,
        root: Id32,
        device: DeviceId,
        device_pq: Vec<u8>,
        ts: u64,
    },
    Revoke {
        person: Id32,
        root: Id32,
        device: DeviceId,
        /// Hasta dónde vale lo suyo en un registro. Va en una declaración
        /// aparte por registro, que solo se enseña a quien lo comparte: la
        /// lista entera diría con quién hablo.
        cut: Option<Cut>,
        ts: u64,
    },
}

impl Claim {
    pub fn person(&self) -> &Id32 {
        match self {
            Claim::Root { person, .. }
            | Claim::Device { person, .. }
            | Claim::Revoke { person, .. } => person,
        }
    }

    pub fn root(&self) -> &Id32 {
        match self {
            Claim::Root { root, .. } | Claim::Device { root, .. } | Claim::Revoke { root, .. } => {
                root
            }
        }
    }
}

/// Lo que vale de un equipo dado de baja en un registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cut {
    pub log: Id32,
    /// Número de su último evento bueno.
    pub seq: u64,
    /// Huella de todos ellos, del primero al último. Sin ella, quien tenga
    /// la clave robada podría firmar otros con los mismos números.
    pub digest: Id32,
}

/// Huella de los eventos de un equipo, del primero al último.
pub fn run_digest(ids: &[Id32]) -> Id32 {
    crypto::derive("friendzz eventos de un equipo v1", ids.as_flattened())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualSig {
    pub sig: Vec<u8>,
    pub pq_sig: Vec<u8>,
}

/// Forma en que una declaración viaja y se guarda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedClaim {
    pub body: Vec<u8>,
    /// En el orden de `signers`, ni una más ni una menos.
    pub sigs: Vec<DualSig>,
}

/// Una clave pública doble.
#[derive(Debug, Clone, Copy)]
pub struct Keys<'a> {
    pub ed: &'a Id32,
    pub pq: &'a [u8],
}

/// Quien firma: las dos claves privadas.
#[derive(Clone, Copy)]
pub struct Signer<'a> {
    pub sk: &'a SecretKey,
    pub pq: &'a PqSigner,
}

fn message(body: &[u8]) -> Vec<u8> {
    [CLAIM_DOMAIN, body].concat()
}

/// Lo justo para saber que una principal dio de baja el primer equipo de una
/// persona: cuándo, y su firma Ed25519 de esa declaración. Cabe en un código,
/// donde la declaración entera no. Solo sirve para desconfiar de ese equipo
/// hasta tenerla.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gone {
    pub ts: u64,
    pub sig: Vec<u8>,
}

impl Gone {
    /// `None` si no es la baja entera del primer equipo.
    pub fn of(signed: &SignedClaim) -> Option<Gone> {
        match signed.claim()? {
            Claim::Revoke { person, device, cut: None, ts, .. } if device == DeviceId::first_of(&person) => {
                Some(Gone { ts, sig: signed.sigs.first()?.sig.clone() })
            }
            _ => None,
        }
    }

    pub fn signed_by(&self, person: &Id32, root: &Id32) -> bool {
        let claim = Claim::Revoke {
            person: *person,
            root: *root,
            device: DeviceId::first_of(person),
            cut: None,
            ts: self.ts,
        };
        let msg = message(&postcard::to_stdvec(&claim).expect("serializar declaración"));
        let check = || {
            let sig: [u8; 64] = self.sig.as_slice().try_into().ok()?;
            PublicKey::from_bytes(root).ok()?.verify(&msg, &Signature::from_bytes(&sig)).ok()
        };
        check().is_some()
    }
}

impl SignedClaim {
    pub fn create(claim: &Claim, signers: &[Signer]) -> SignedClaim {
        let body = postcard::to_stdvec(claim).expect("serializar declaración");
        let msg = message(&body);
        SignedClaim {
            sigs: signers
                .iter()
                .map(|s| DualSig {
                    sig: s.sk.sign(&msg).to_bytes().to_vec(),
                    pq_sig: s.pq.sign(&msg),
                })
                .collect(),
            body,
        }
    }

    /// «La principal de `person` es `root`.»
    pub fn root(person: Signer, root: &Root) -> SignedClaim {
        let card = card_message(&pq_pin(person.pq.public()), &root.pin());
        let claim = Claim::Root {
            person: *person.sk.public().as_bytes(),
            person_pq: person.pq.public().to_vec(),
            root: *root.sk.public().as_bytes(),
            root_pq: root.pq.public().to_vec(),
            rendezvous: root.rendezvous,
            card: person.sk.sign(&card).to_bytes().to_vec(),
        };
        Self::create(&claim, &[person, root.signer()])
    }

    /// Una cuenta que se llama como su principal.
    #[cfg(test)]
    pub fn own_root(root: &Root) -> SignedClaim {
        let (id, pq) = (*root.sk.public().as_bytes(), root.pq.public().to_vec());
        let claim = Claim::Root {
            person: id,
            person_pq: pq.clone(),
            root: id,
            root_pq: pq,
            rendezvous: root.rendezvous,
            card: Vec::new(),
        };
        Self::create(&claim, &[root.signer()])
    }

    /// «`device` es de `person`.»
    #[cfg_attr(not(test), expect(dead_code, reason = "se usa al añadir y quitar equipos"))]
    pub fn device(person: &Id32, root: Signer, device: Signer, ts: u64) -> SignedClaim {
        let claim = Claim::Device {
            person: *person,
            root: *root.sk.public().as_bytes(),
            device: DeviceId(*device.sk.public().as_bytes()),
            device_pq: device.pq.public().to_vec(),
            ts,
        };
        Self::create(&claim, &[root, device])
    }

    /// «`device` ya no es de `person`.»
    #[cfg_attr(not(test), expect(dead_code, reason = "se usa al añadir y quitar equipos"))]
    pub fn revoke(
        person: &Id32,
        root: Signer,
        device: DeviceId,
        cut: Option<Cut>,
        ts: u64,
    ) -> SignedClaim {
        let claim = Claim::Revoke {
            person: *person,
            root: *root.sk.public().as_bytes(),
            device,
            cut,
            ts,
        };
        Self::create(&claim, &[root])
    }

    /// Huella del contenido: dos copias de lo mismo son la misma.
    pub fn id(&self) -> Id32 {
        *blake3::hash(&self.body).as_bytes()
    }

    /// Lo que dice, sin comprobar aún quién lo firma. `None` si no se
    /// entiende o si sobra algo.
    pub fn claim(&self) -> Option<Claim> {
        let (claim, rest) = postcard::take_from_bytes::<Claim>(&self.body).ok()?;
        rest.is_empty().then_some(claim)
    }

    /// Si la firman exactamente esas claves, en ese orden, con las dos
    /// firmas cada una.
    pub fn signed_by(&self, keys: &[Keys]) -> bool {
        let msg = message(&self.body);
        self.sigs.len() == keys.len()
            && keys.iter().zip(&self.sigs).all(|(key, s)| {
                let ed = || {
                    let sig: [u8; 64] = s.sig.as_slice().try_into().ok()?;
                    let public = PublicKey::from_bytes(key.ed).ok()?;
                    public.verify(&msg, &Signature::from_bytes(&sig)).ok()
                };
                ed().is_some() && crypto::pq_verify(key.pq, &msg, &s.pq_sig)
            })
    }
}

/// Lo que firma la persona, solo con Ed25519, para que un código pueda decir
/// cuál es su principal sin que otro ponga la suya. La firma post-cuántica no
/// cabe en un código; va en la declaración, que se comprueba después.
fn card_message(pq_pin: &Id32, root_pin: &Id32) -> Vec<u8> {
    [CARD_DOMAIN, pq_pin, root_pin].concat()
}

pub fn card_ok(person: &Id32, pq_pin: &Id32, root_pin: &Id32, card: &[u8]) -> bool {
    let check = || {
        let sig: [u8; 64] = card.try_into().ok()?;
        let key = PublicKey::from_bytes(person).ok()?;
        key.verify(&card_message(pq_pin, root_pin), &Signature::from_bytes(&sig)).ok()
    };
    check().is_some()
}

/// Quién firma los eventos del equipo de un certificado.
pub fn author_of(person: &Id32, device: DeviceId, pq: &[u8]) -> Option<AuthorId> {
    By::new(person, device, pq).map(|by| by.author())
}

/// Las dos claves de la principal. Solo existen mientras se firma con ellas.
pub struct Root {
    sk: SecretKey,
    pq: PqSigner,
    rendezvous: Id32,
}

impl Root {
    /// A partir de la semilla de las 12 palabras: una clave para cada uso.
    pub fn from_seed(seed: &[u8]) -> Root {
        let ed = Zeroizing::new(crypto::derive("friendzz principal Ed25519 v1", seed));
        let pq = Zeroizing::new(crypto::derive("friendzz principal ML-DSA-65 v1", seed));
        let meet = Zeroizing::new(crypto::derive("friendzz dirección de recuperación v1", seed));
        Root {
            rendezvous: *SecretKey::from_bytes(&meet).public().as_bytes(),
            sk: SecretKey::from_bytes(&ed),
            pq: PqSigner::from_seed(&pq),
        }
    }

    pub fn signer(&self) -> Signer<'_> {
        Signer {
            sk: &self.sk,
            pq: &self.pq,
        }
    }

    #[cfg(test)]
    pub fn rendezvous(&self) -> Id32 {
        self.rendezvous
    }

    pub fn pin(&self) -> Id32 {
        root_pin(self.sk.public().as_bytes(), self.pq.public())
    }
}

/// Huella de una clave principal, para los códigos de contacto.
pub fn root_pin(root: &Id32, root_pq: &[u8]) -> Id32 {
    crypto::derive(
        "friendzz huella de clave principal v1",
        &[root.as_slice(), root_pq].concat(),
    )
}

/// Lo que decide el dueño de un servidor con sus palabras (apartado 6 del
/// paso 1). Lo firma su principal; va dentro de un `Payload::ServerAct`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerAct {
    pub server: Id32,
    pub owner: Id32,
    /// Qué dueño es: 0 quien lo creó, 1 el siguiente. Sin él, una firma
    /// antigua se podría volver a usar.
    pub turn: u32,
    /// El equipo que tiene la pluma: solo en su numeración vale.
    pub pen: AuthorId,
    /// Huella del de la cesión anterior; ceros en el turno 0.
    pub prev: Id32,
    pub act: Act,
}

/// Los tipos nuevos se añaden al final: uno que no se entienda no vale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    Delete,
    /// Cede el servidor a `to`, que aceptó con la respuesta `answer`. `last`
    /// dice hasta dónde manda quien cede en cada uno de sus equipos.
    Pass {
        to: Id32,
        answer: Id32,
        last: Vec<(AuthorId, u64, Id32)>,
    },
}

/// Un `ServerAct` firmado: `(cuerpo, firma, firma post-cuántica)`.
pub struct SignedAct {
    pub body: Vec<u8>,
    pub sig: Vec<u8>,
    pub pq_sig: Vec<u8>,
}

impl ServerAct {
    pub fn sign(&self, root: &Root) -> SignedAct {
        let body = postcard::to_stdvec(self).expect("serializar decisión");
        let msg = [ACT_DOMAIN, &body].concat();
        SignedAct {
            sig: root.sk.sign(&msg).to_bytes().to_vec(),
            pq_sig: root.pq.sign(&msg),
            body,
        }
    }

    /// Lo que dice, si lo firma esa principal con las dos firmas y no sobra
    /// nada.
    pub fn open(body: &[u8], sig: &[u8], pq_sig: &[u8], root: &Id32, root_pq: &[u8]) -> Option<ServerAct> {
        let (act, rest) = postcard::take_from_bytes::<ServerAct>(body).ok()?;
        if !rest.is_empty() {
            return None;
        }
        let msg = [ACT_DOMAIN, body].concat();
        let sig: [u8; 64] = sig.try_into().ok()?;
        PublicKey::from_bytes(root).ok()?.verify(&msg, &Signature::from_bytes(&sig)).ok()?;
        crypto::pq_verify(root_pq, &msg, pq_sig).then_some(act)
    }

    /// Huella de uno firmado: la que cita el siguiente en `prev`.
    pub fn digest(body: &[u8]) -> Id32 {
        crypto::derive("friendzz huella de decisión de servidor v1", body)
    }
}

/// La principal de `person` según una declaración `Root` guardada en un
/// evento, si es suya y la firman las claves que dice. Sin mirar perfiles:
/// lo mismo en todos los equipos.
pub fn root_in(claim: &[u8], person: &Id32) -> Option<(Id32, Vec<u8>)> {
    let signed: SignedClaim = postcard::from_bytes(claim).ok()?;
    let Claim::Root { person: p, person_pq, root, root_pq, card, .. } = signed.claim()? else {
        return None;
    };
    if &p != person {
        return None;
    }
    let person_key = Keys { ed: &p, pq: &person_pq };
    let ok = if p == root {
        person_pq == root_pq && card.is_empty() && signed.signed_by(&[person_key])
    } else {
        card_ok(&p, &pq_pin(&person_pq), &root_pin(&root, &root_pq), &card)
            && signed.signed_by(&[person_key, Keys { ed: &root, pq: &root_pq }])
    };
    ok.then_some((root, root_pq))
}
