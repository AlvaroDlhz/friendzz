//! Las 12 palabras de una cuenta (BIP39) y la clave principal que sale de
//! ellas.
//!
//! Aquí las palabras nunca salen en `Debug` ni en un error: los fallos no
//! dicen qué se escribió.

use std::fmt;

use bip39::{Language, Mnemonic};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use zeroize::Zeroizing;

use crate::{account::Root, crypto};

pub const WORDS: usize = 12;
/// Palabras que hay que escribir para demostrar que están apuntadas.
pub const CONFIRM_WORDS: usize = 3;

/// Idioma de las palabras. No es siempre el de la interfaz: no hay lista
/// oficial en alemán y se usa la inglesa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
    Fr,
    It,
    Pt,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::En, Lang::Es, Lang::Fr, Lang::It, Lang::Pt];

    /// El que le toca a quien usa friendzz en ese idioma.
    pub fn for_ui(code: &str) -> Lang {
        let base = code.split(['-', '_']).next().unwrap_or(code);
        Self::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(base))
            .unwrap_or(Lang::En)
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::It => "it",
            Lang::Pt => "pt",
        }
    }

    fn list(self) -> Language {
        match self {
            Lang::En => Language::English,
            Lang::Es => Language::Spanish,
            Lang::Fr => Language::French,
            Lang::It => Language::Italian,
            Lang::Pt => Language::Portuguese,
        }
    }

    /// La palabra de la lista, escrita con o sin tildes o mayúsculas.
    /// Ninguna lista tiene dos que solo se distingan en eso.
    fn find(self, word: &str) -> Option<&'static str> {
        let plain = Zeroizing::new(plain(word));
        self.list()
            .word_list()
            .iter()
            .find(|w| plain.chars().eq(w.nfkd().filter(|c| !is_combining_mark(*c))))
            .copied()
    }
}

fn plain(word: &str) -> String {
    word.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Por qué no vale lo escrito. No lleva nada de ello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// Faltan o sobran palabras, alguna no existe o el control no cuadra.
    Wrong,
    /// Vale en varios idiomas y cada uno da otra cuenta: hay que elegir.
    Ambiguous(Vec<Lang>),
}

/// Doce palabras válidas. Se borran de la memoria al soltarlas.
pub struct Phrase {
    words: Mnemonic,
    lang: Lang,
}

impl fmt::Debug for Phrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Phrase(…)")
    }
}

impl Phrase {
    /// Nuevas, con 128 bits del generador seguro del sistema.
    pub fn generate(lang: Lang) -> Phrase {
        let entropy = Zeroizing::new(crypto::random::<16>());
        Self::from_entropy(lang, &entropy)
    }

    pub fn from_entropy(lang: Lang, entropy: &[u8; 16]) -> Phrase {
        Phrase {
            words: Mnemonic::from_entropy_in(lang.list(), entropy).expect("128 bits son 12 palabras"),
            lang,
        }
    }

    /// Lo que escribe una persona. Con `lang`, solo en ese idioma.
    pub fn read(text: &str, lang: Option<Lang>) -> Result<Phrase, ReadError> {
        let mut found: Vec<Phrase> = Lang::ALL
            .into_iter()
            .filter(|l| lang.is_none_or(|lang| lang == *l))
            .filter_map(|l| Self::read_in(text, l))
            .collect();
        match found.len() {
            0 => Err(ReadError::Wrong),
            1 => Ok(found.remove(0)),
            _ => Err(ReadError::Ambiguous(found.iter().map(|p| p.lang).collect())),
        }
    }

    fn read_in(text: &str, lang: Lang) -> Option<Phrase> {
        let words: Vec<&str> = text
            .split_whitespace()
            .map(|w| lang.find(w))
            .collect::<Option<_>>()?;
        if words.len() != WORDS {
            return None;
        }
        let exact = Zeroizing::new(words.join(" "));
        let words = Mnemonic::parse_in(lang.list(), exact.as_str()).ok()?;
        Some(Phrase { words, lang })
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// Para enseñarlas. Se escriben con las tildes unidas a su letra.
    pub fn words(&self) -> Vec<String> {
        self.words.words().map(|w| w.nfc().collect()).collect()
    }

    pub fn entropy(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.words.to_entropy())
    }

    /// Si `words` son las de esas posiciones (la primera es la 0), y son
    /// bastantes para dar por hecho que están apuntadas.
    pub fn confirms(&self, words: &[(usize, String)]) -> bool {
        let mut asked: Vec<usize> = words.iter().map(|(n, _)| *n).collect();
        asked.sort_unstable();
        asked.dedup();
        asked.len() == words.len()
            && asked.len() >= CONFIRM_WORDS
            && words.iter().all(|(n, word)| {
                let mine = self.words.words().nth(*n);
                mine.is_some() && self.lang.find(word.trim()) == mine
            })
    }

    /// La clave principal de la cuenta, siempre la misma para las mismas
    /// palabras en el mismo idioma.
    pub fn root(&self) -> Root {
        let seed = Zeroizing::new(self.words.to_seed(""));
        Root::from_seed(&*seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data_encoding::HEXLOWER;

    /// Vectores oficiales de BIP39 y otros calculados aparte, con las listas
    /// del BIP y sin esta biblioteca: tipo, idioma, azar, palabras, semilla.
    const VECTORS: &str = include_str!("../tests/datos/frases.txt");

    fn vectors(kind: &str) -> Vec<Vec<&'static str>> {
        VECTORS
            .lines()
            .map(|l| l.split('\t').collect::<Vec<_>>())
            .filter(|v| v[0] == kind)
            .collect()
    }

    fn entropy(hex: &str) -> [u8; 16] {
        HEXLOWER.decode(hex.as_bytes()).unwrap().try_into().unwrap()
    }

    #[test]
    fn vectores_de_bip39() {
        let official = vectors("oficial");
        assert_eq!(official.len(), 8);
        for v in &official {
            let p = Phrase::from_entropy(Lang::En, &entropy(v[2]));
            assert_eq!(p.words().join(" "), v[3]);
            assert_eq!(HEXLOWER.encode(&p.words.to_seed("TREZOR")), v[4]);
        }
        let ours = vectors("propio");
        assert_eq!(ours.len(), 8 * Lang::ALL.len());
        for v in &ours {
            let lang = Lang::for_ui(v[1]);
            assert_eq!(lang.code(), v[1]);
            let p = Phrase::from_entropy(lang, &entropy(v[2]));
            assert_eq!(HEXLOWER.encode(&p.words.to_seed("")), v[4]);
            // Se lee igual con las tildes separadas, unidas o sin ellas, en
            // mayúsculas y con espacios de más.
            let joined = p.words().join(" ");
            for text in [
                v[3].to_string(),
                joined.clone(),
                plain(&joined),
                format!("  {}\n", joined.to_uppercase().replace(' ', "  ")),
            ] {
                let read = Phrase::read(&text, Some(lang)).unwrap();
                assert_eq!(*read.entropy(), entropy(v[2]));
                assert_eq!(read.root().pin(), p.root().pin());
            }
        }
    }

    /// De las palabras a las claves. Si esto cambia, las cuentas que ya
    /// existen dejan de poder recuperarse: no se toca.
    #[test]
    fn las_claves_no_cambian() {
        let got: Vec<String> = vectors("propio")[..10]
            .iter()
            .map(|v| {
                let p = Phrase::read(v[3], Some(Lang::for_ui(v[1]))).unwrap();
                let root = p.root();
                format!(
                    "{} {} {}",
                    v[1],
                    HEXLOWER.encode(&root.pin()),
                    HEXLOWER.encode(&root.rendezvous())
                )
            })
            .collect();
        let want: Vec<&str> = include_str!("../tests/datos/principales.txt").lines().collect();
        assert_eq!(got, want);
    }

    #[test]
    fn frase_que_vale_en_dos_idiomas() {
        let both = vectors("ambigua");
        assert_eq!(both.len(), 2);
        for v in both {
            let langs: Vec<Lang> = v[1].split('/').map(Lang::for_ui).collect();
            assert_eq!(
                Phrase::read(v[3], None).unwrap_err(),
                ReadError::Ambiguous(langs.clone())
            );
            let pins = langs.iter().map(|l| {
                let p = Phrase::read(v[3], Some(*l)).unwrap();
                assert_eq!(p.lang(), *l);
                p.root().pin()
            });
            let pins: Vec<_> = pins.collect();
            assert_ne!(pins[0], pins[1]);
        }
    }

    #[test]
    fn frases_mal_escritas_y_confirmacion() {
        let p = Phrase::from_entropy(Lang::Es, &[7; 16]);
        let words = p.words();
        let wrong = |w: &[String]| {
            assert_eq!(Phrase::read(&w.join(" "), None).unwrap_err(), ReadError::Wrong);
        };
        wrong(&[]);
        wrong(&words[..11]);
        wrong(&[&words[..], &words[..1]].concat());
        let mut typo = words.clone();
        typo[3] = "zzzz".into();
        wrong(&typo);
        assert_eq!(Phrase::read(&words.join(" "), Some(Lang::It)).unwrap_err(), ReadError::Wrong);
        // Una frase de 24 palabras, buena para BIP39, aquí no lo es.
        let long = Mnemonic::from_entropy_in(Language::Spanish, &[7; 32]).unwrap();
        assert_eq!(Phrase::read(&long.to_string(), None).unwrap_err(), ReadError::Wrong);

        let ask = |ns: &[usize]| -> Vec<(usize, String)> {
            ns.iter().map(|n| (*n, words[*n].clone())).collect()
        };
        assert!(p.confirms(&ask(&[2, 5, 9])));
        assert!(p.confirms(&[(2, plain(&words[2]).to_uppercase()), ask(&[5])[0].clone(), ask(&[9])[0].clone()]));
        assert!(!p.confirms(&ask(&[2, 5])));
        assert!(!p.confirms(&ask(&[2, 2, 2])));
        assert!(!p.confirms(&[]));
        let mut bad = ask(&[2, 5, 9]);
        bad[1].1 = words[6].clone();
        assert!(!p.confirms(&bad));
        bad[1] = (40, "zzzz".into());
        assert!(!p.confirms(&bad));
    }

    #[test]
    fn las_palabras_no_salen_en_debug() {
        let p = Phrase::generate(Lang::Es);
        assert_eq!(format!("{p:?}"), "Phrase(…)");
        assert_eq!(p.words().len(), WORDS);
        assert_ne!(*p.entropy(), *Phrase::generate(Lang::Es).entropy());
        // Sin lista propia, la inglesa.
        assert_eq!(Lang::for_ui("de"), Lang::En);
        assert_eq!(Lang::for_ui("pt-BR"), Lang::Pt);
    }
}
