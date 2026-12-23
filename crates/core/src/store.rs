//! Almacenamiento local en SQLite y reglas de validación de eventos.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

use data_encoding::BASE64;
use iroh::SecretKey;
use rusqlite::{Connection, OptionalExtension, ToSql, Transaction, params};
use tracing::warn;
use zeroize::Zeroizing;

use crate::{
    account::{
        Claim, Cut as ClaimCut, Keys, Gone, MAX_CLAIMS, MAX_DEVICES, MAX_ROOTS, PERSON_CLAIMS, SENDER_CLAIMS, STRANGER_CLAIMS,
        STRANGER_EACH, SignedClaim, author_of, card_ok, root_pin, run_digest,
    },
    crypto::{self, Key, PqSigner},
    error::{Error, Result},
    event::{
        AuthorId, By, DeviceId, DeviceProfile, Known, MAX_KNOWN, chain_next, known_of, pq_pin,
        BoardItemId, ChannelId, DM_CHANNEL, EpochId, Event, EventBody, Id32,
        MAX_BOARD_ITEMS,
        Payload, STATUS_INVISIBLE, SignedEvent, SignedProfile, decode_body, dm_log_id, epoch_id,
        hex, open_payload, pq_sign_event, seal_payload, server_log_id, status_name, valid_artifact,
        valid_board_put, valid_emoji, valid_name, valid_poll,
        valid_poll_vote, valid_text, handle_from_name, handle_suffix, valid_handle,
        valid_mentions, valid_task, valid_skill_edges, valid_wiki, wiki_votes_needed, now_ms, open_private, valid_calendar,
    },
    files::{
        DEFAULT_FILE_LIMIT, FileRef, FileStore, PackRef, thumb_mime, valid_sticker,
    },
    links::{self, LinkPreview},
    proto::LogClock,
    views::{
        BoardItemView, CalendarEventView, CalendarPersonView, DraftView, TaskView, WikiArticleView, ChannelView, ContactView, FileView, InboxView, LinkItem, LinkView,
        MediaCounts, PreviewView,
        BanView, GifView, MemberView, MessageView, PollOptionView, PollView, ReactionView, ReplyView,
        ServerView, StickerPackView,
        StickerRefView, StickerView, MentionView, PersonView, ThreadView, HostView,
    },
};

mod content;
mod orders;

/// Ajuste: de quién se descargan solas las imágenes.
pub const AUTO_IMAGES: &str = "auto_images";
pub const AUTO_IMAGES_MODES: [&str; 3] = ["all", "contacts", "none"];
/// Cuánto tiempo es «recién llegado» quien entra a un servidor.
pub const NEWCOMER_MS: u64 = 3 * 24 * 3600 * 1000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS peers(
    id BLOB PRIMARY KEY,
    name TEXT,
    profile_ts INTEGER NOT NULL DEFAULT 0,
    profile_sig BLOB,
    addr BLOB,
    avatar BLOB,
    status INTEGER NOT NULL DEFAULT 0,
    status_text TEXT NOT NULL DEFAULT '',
    pq_key BLOB,
    pq_pin BLOB,
    profile_pq_sig BLOB
);
-- Fotos de perfil e iconos de servidor, por huella.
CREATE TABLE IF NOT EXISTS blobs(
    hash BLOB PRIMARY KEY,
    data BLOB NOT NULL
);
-- kind: 0 = conversación directa, 1 = servidor
CREATE TABLE IF NOT EXISTS logs(
    id BLOB PRIMARY KEY,
    kind INTEGER NOT NULL,
    name TEXT,
    owner BLOB,
    peer BLOB,
    created INTEGER NOT NULL,
    icon BLOB,
    description TEXT NOT NULL DEFAULT '',
    -- Salí de este servidor: sigue guardado, pero no se enseña ni recibe.
    gone INTEGER NOT NULL DEFAULT 0,
    -- Solo el dueño y los administradores pueden invitar, y desde cuándo.
    invites_closed INTEGER NOT NULL DEFAULT 0,
    invites_ts INTEGER NOT NULL DEFAULT 0
);
-- Cuándo se dio de alta y cuándo salió cada miembro, según los eventos: si
-- llegan desordenados, vale lo más reciente.
CREATE TABLE IF NOT EXISTS member_times(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    added INTEGER NOT NULL DEFAULT 0,
    gone INTEGER NOT NULL DEFAULT 0,
    -- El evento con el que el dueño lo expulsó, si salió así.
    kick BLOB,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- Nombramientos y ceses de administradores, en el orden en que los firmó el
-- dueño (`at`). Cada uno vale para los eventos del miembro posteriores a
-- `seq`, el último que el dueño le conocía al firmarlo.
CREATE TABLE IF NOT EXISTS roles(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    at INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    admin INTEGER NOT NULL,
    PRIMARY KEY(log, member, at)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS events(
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    id BLOB NOT NULL UNIQUE,
    log BLOB NOT NULL,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    body BLOB NOT NULL,
    sig BLOB NOT NULL,
    pq_sig BLOB,
    UNIQUE(log, author, seq)
);
-- Lo que se apunta de cada evento al guardarlo (`n` es el de `events`). Va
-- aparte para no reescribir cada evento, con sus firmas, al actualizar una
-- base anterior.
CREATE TABLE IF NOT EXISTS arrivals(
    n INTEGER PRIMARY KEY,
    -- Huella de la historia de su autor hasta este evento.
    chain BLOB NOT NULL,
    -- Cuándo llegó: lo que se enseña es su hora o esta, si es anterior.
    llegada INTEGER
);
-- Solo al actualizar una base anterior: los eventos que son órdenes, según
-- se van recorriendo, para no recorrerlos todos otra vez al pasarlas a
-- `orders`. Después queda vacía.
CREATE TABLE IF NOT EXISTS orders_found(n INTEGER PRIMARY KEY, log BLOB NOT NULL);
-- Lo que conocía quien firmó cada orden, alta o salida (`Known`): de cada
-- autor, hasta qué número y con qué huella. Solo cuenta lo comprobado: tener
-- ese evento con esa misma huella.
CREATE TABLE IF NOT EXISTS known(
    log BLOB NOT NULL,
    signer BLOB NOT NULL,
    seq INTEGER NOT NULL,
    author BLOB NOT NULL,
    upto INTEGER NOT NULL,
    chain BLOB NOT NULL,
    PRIMARY KEY(log, signer, seq, author)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS known_author ON known(log, author, upto);
-- Autores con dos historias distintas, o de los que alguien dijo una huella
-- que no es la suya. No se sabe cuál de los dos miente.
CREATE TABLE IF NOT EXISTS forks(
    log BLOB NOT NULL,
    author BLOB NOT NULL,
    signer BLOB NOT NULL,
    PRIMARY KEY(log, author, signer)
) WITHOUT ROWID;
-- Las órdenes de cada servidor (también altas y salidas), aparte del
-- contenido: de ellas sale quién manda, quién está y qué vale. `list`: si
-- lleva detrás lo que conocía quien la firmó.
CREATE TABLE IF NOT EXISTS orders(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    list INTEGER NOT NULL,
    -- A quién da de alta, si es un alta.
    added BLOB
);
CREATE INDEX IF NOT EXISTS orders_log ON orders(log, author);
CREATE INDEX IF NOT EXISTS orders_added ON orders(log, added) WHERE added IS NOT NULL;
-- Quién es administrador ahora, según las órdenes.
-- Qué cambia cada contenido (el cuerpo va cifrado): un mensaje, tarea,
-- artículo o evento del calendario, un elemento del tablero, el @ de
-- alguien. `child` si es una conversación colgada de `target`; `channel`, el
-- canal en que crea algo; `kind`, de qué depende además (ver `content`).
CREATE TABLE IF NOT EXISTS targets(
    n INTEGER NOT NULL,
    log BLOB NOT NULL,
    target BLOB NOT NULL,
    child INTEGER NOT NULL DEFAULT 0,
    channel BLOB,
    kind INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(n, target)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS targets_target ON targets(log, target);
CREATE INDEX IF NOT EXISTS targets_channel ON targets(log, channel) WHERE channel IS NOT NULL;
CREATE INDEX IF NOT EXISTS targets_kind ON targets(log, kind) WHERE kind != 0;
-- De quien ya no está en un servidor, hasta qué número de cada autor suyo
-- cuenta lo que firmó. Lo de quien no está ni aquí ni dentro no cuenta.
CREATE TABLE IF NOT EXISTS reach(
    log BLOB NOT NULL,
    author BLOB NOT NULL,
    upto INTEGER NOT NULL,
    PRIMARY KEY(log, author)
) WITHOUT ROWID;
-- Quien está fuera de un servidor por una orden sin lista (expulsión, veto
-- o salida de antes de las listas): de lo suyo cuenta lo firmado antes de
-- `before_ts`, la hora de esa orden. En el equipo con que salió, si lo
-- dice `reach`, manda `reach`.
CREATE TABLE IF NOT EXISTS kept(
    log BLOB NOT NULL,
    person BLOB NOT NULL,
    before_ts INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, person)
) WITHOUT ROWID;
-- Si cada persona era administradora en cada evento suyo: con `author` a
-- ceros, en lo que ninguna decisión conoce; con un autor, desde qué número
-- de los suyos.
CREATE TABLE IF NOT EXISTS admin_at(
    log BLOB NOT NULL,
    person BLOB NOT NULL,
    author BLOB NOT NULL,
    from_seq INTEGER NOT NULL,
    admin INTEGER NOT NULL,
    PRIMARY KEY(log, person, author, from_seq)
) WITHOUT ROWID;
-- Quién era dueño en cada evento suyo: de `from_seq` a `to_seq` de ese
-- autor, o de cualquiera con `author` a ceros.
CREATE TABLE IF NOT EXISTS owner_at(
    log BLOB NOT NULL,
    person BLOB NOT NULL,
    author BLOB NOT NULL,
    from_seq INTEGER NOT NULL,
    to_seq INTEGER NOT NULL,
    PRIMARY KEY(log, person, author, from_seq)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS admins(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- Lo que llegó a un servidor cuando ya estaba en él, aunque su hora diga que
-- es de antes de entrar: cuenta como no leído. Ver `note_late`.
CREATE TABLE IF NOT EXISTS late(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS members(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS channels(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    name TEXT NOT NULL,
    created INTEGER NOT NULL,
    kind INTEGER NOT NULL DEFAULT 0,
    -- Un canal de voz pensado para entrar con cámara.
    video INTEGER NOT NULL DEFAULT 0,
    -- Puesto en la lista, si el dueño los ha ordenado.
    pos INTEGER,
    -- Los eliminados se recuerdan para no aceptar nada más en ellos.
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS messages(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    ts INTEGER NOT NULL,
    text TEXT NOT NULL,
    reply_to BLOB,
    edited INTEGER NOT NULL DEFAULT 0,
    file BLOB,
    file_id BLOB,
    file_kind INTEGER,
    pack BLOB,
    pack_id BLOB,
    gif INTEGER
);
CREATE TABLE IF NOT EXISTS gif_favs(
    file_id BLOB PRIMARY KEY,
    file BLOB NOT NULL,
    ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS packs(
    id BLOB PRIMARY KEY,
    ref BLOB NOT NULL,
    mine INTEGER NOT NULL,
    ready INTEGER NOT NULL,
    ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS pack_files(
    pack BLOB NOT NULL,
    n INTEGER NOT NULL,
    file_id BLOB NOT NULL,
    file BLOB NOT NULL,
    PRIMARY KEY(pack, n)
);
CREATE INDEX IF NOT EXISTS pack_files_file ON pack_files(file_id);
CREATE TABLE IF NOT EXISTS links(
    message BLOB NOT NULL,
    n INTEGER NOT NULL,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    ts INTEGER NOT NULL,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    site TEXT NOT NULL DEFAULT '',
    image BLOB,
    PRIMARY KEY(message, n)
);
CREATE INDEX IF NOT EXISTS links_chat ON links(log, channel, ts, message);
CREATE TABLE IF NOT EXISTS reactions(
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    author BLOB NOT NULL,
    emoji TEXT NOT NULL,
    UNIQUE(message, author, emoji)
);
CREATE INDEX IF NOT EXISTS messages_chat ON messages(log, channel, ts);
CREATE TABLE IF NOT EXISTS invites(
    token BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    created INTEGER NOT NULL DEFAULT 0,
    -- Sin fecha no caduca; sin máximo vale las veces que haga falta.
    expires INTEGER,
    max_uses INTEGER,
    uses INTEGER NOT NULL DEFAULT 0
);
-- Qué equipos del dueño han alojado cada servidor, según lo firmaron ellos.
-- Conocían las invitaciones de todos.
CREATE TABLE IF NOT EXISTS hosted(
    log BLOB NOT NULL,
    device BLOB NOT NULL,
    PRIMARY KEY(log, device)
);
-- Silencios que el dueño o un administrador ponen a un miembro: desde `at`
-- hasta `until` lo que escriba no cuenta. Vale el más reciente anterior a
-- cada mensaje; uno con `until` 0 levanta el silencio.
CREATE TABLE IF NOT EXISTS mutes(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    at INTEGER NOT NULL,
    until INTEGER NOT NULL,
    PRIMARY KEY(log, member, at)
) WITHOUT ROWID;
-- Cada cambio del tamaño máximo de los archivos de un servidor. Un archivo
-- se mide con el que valía cuando se envió.
CREATE TABLE IF NOT EXISTS file_limits(
    log BLOB NOT NULL,
    at INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY(log, at)
) WITHOUT ROWID;
-- Cada cambio de quién puede enviar archivos a un servidor: cualquiera
-- (`open`) o solo el dueño y los administradores.
CREATE TABLE IF NOT EXISTS file_policies(
    log BLOB NOT NULL,
    at INTEGER NOT NULL,
    open INTEGER NOT NULL,
    PRIMARY KEY(log, at)
) WITHOUT ROWID;
-- Mensajes que quitó un moderador. Se recuerdan para no enseñarlos si
-- llegan después que la orden de quitarlos.
CREATE TABLE IF NOT EXISTS removed(
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    by_owner INTEGER NOT NULL,
    PRIMARY KEY(log, message)
) WITHOUT ROWID;
-- Lo que vota cada persona en una encuesta: las posiciones de las opciones
-- que elige. Se guarda aunque la encuesta aún no haya llegado.
CREATE TABLE IF NOT EXISTS poll_votes(
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    author BLOB NOT NULL,
    options BLOB NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(message, author)
) WITHOUT ROWID;
-- Hasta qué evento (`events.n`) he leído cada conversación o canal. Se
-- cuenta por orden de llegada y no por fecha: lo que alguien escribió sin
-- conexión llega tarde con fecha antigua, y sigue siendo nuevo para mí.
-- El @ que cada uno dice tener en cada registro, y desde cuándo.
CREATE TABLE IF NOT EXISTS handles(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    handle TEXT NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- El @ que el dueño de un servidor le puso a un miembro que lo tenía
-- repetido. Vale mientras sea posterior al que el miembro eligió.
CREATE TABLE IF NOT EXISTS handle_fixes(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    handle TEXT NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- Menciones de cada mensaje. `who` vacío es a todos.
CREATE TABLE IF NOT EXISTS mentions(
    message BLOB NOT NULL,
    start INTEGER NOT NULL,
    len INTEGER NOT NULL,
    who BLOB NOT NULL,
    log BLOB NOT NULL,
    PRIMARY KEY(message, start)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reads(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    n INTEGER NOT NULL,
    PRIMARY KEY(log, channel)
) WITHOUT ROWID;
-- Hasta dónde he leído cada conversación de un mensaje.
CREATE TABLE IF NOT EXISTS thread_reads(
    log BLOB NOT NULL,
    root BLOB NOT NULL,
    n INTEGER NOT NULL,
    PRIMARY KEY(log, root)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pending_joins(
    log BLOB PRIMARY KEY,
    token BLOB NOT NULL,
    -- El equipo al que se lo pido, no la persona.
    inviter BLOB NOT NULL
);
-- A qué equipos pedí entrar y aún no me han dicho que no.
CREATE TABLE IF NOT EXISTS join_via(
    log BLOB NOT NULL,
    device BLOB NOT NULL,
    PRIMARY KEY(log, device)
) WITHOUT ROWID;
-- Sin uso: la creó una versión anterior y siempre ha estado vacía.
CREATE TABLE IF NOT EXISTS devices(
    device BLOB PRIMARY KEY,
    person BLOB NOT NULL,
    addr BLOB
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS devices_person ON devices(person);
-- Quién hay detrás de cada autor que no es el primer equipo de su persona.
-- Sale de la firma de sus eventos y no cambia nunca.
CREATE TABLE IF NOT EXISTS authors(
    author BLOB PRIMARY KEY,
    person BLOB NOT NULL,
    device BLOB NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS authors_person ON authors(person);
-- La principal que vale de cada persona (`root`). `pin` es su huella, si vino
-- en un código antes que la propia clave. `conflict`: alguien presentó otra,
-- bien firmada. `wary`: me dieron un código que dice que su primer equipo ya
-- no es suyo; hasta que me lo aclare otro, ni lo llamo ni lo dejo entrar.
-- `gone`: la prueba que traía (`Gone`). Con ella no basta con que otro equipo
-- no mencione la baja: puede que él tampoco la sepa.
CREATE TABLE IF NOT EXISTS accounts(
    person BLOB PRIMARY KEY,
    root BLOB,
    pin BLOB,
    conflict INTEGER NOT NULL DEFAULT 0,
    wary INTEGER NOT NULL DEFAULT 0,
    gone BLOB
) WITHOUT ROWID;
-- Todas las principales que alguien presentó, valgan o no.
CREATE TABLE IF NOT EXISTS roots(
    person BLOB NOT NULL,
    root BLOB NOT NULL,
    root_pq BLOB NOT NULL,
    rendezvous BLOB NOT NULL,
    card BLOB NOT NULL,
    PRIMARY KEY(person, root)
) WITHOUT ROWID;
-- Los certificados de cada principal. Un equipo puede estar en los de varias
-- personas: con cada una es un autor distinto.
CREATE TABLE IF NOT EXISTS certs(
    person BLOB NOT NULL,
    root BLOB NOT NULL,
    author BLOB NOT NULL,
    device BLOB NOT NULL,
    pq_key BLOB NOT NULL,
    PRIMARY KEY(person, root, author)
) WITHOUT ROWID;
-- El último perfil que ha firmado cada equipo de una persona que tiene más de
-- uno, tal como llegó. En cuanto hay alguno, aunque su equipo acabe de baja,
-- lo que diga el `SignedProfile` de esa persona no cuenta. `ahead`: 1 si su hora
-- está aún demasiado lejos para enseñarlo; 2 si está tan lejos que ni se
-- admitiría, porque se guardó con el reloj mal puesto. Ese no se borra, por si
-- el que está mal es el reloj de ahora, pero no manda sobre ningún otro.
CREATE TABLE IF NOT EXISTS device_profiles(
    person BLOB NOT NULL,
    device BLOB NOT NULL,
    ts INTEGER NOT NULL,
    ahead INTEGER NOT NULL,
    name TEXT NOT NULL,
    avatar BLOB,
    status INTEGER NOT NULL,
    status_text TEXT NOT NULL,
    body BLOB NOT NULL,
    sig BLOB NOT NULL,
    pq_sig BLOB NOT NULL,
    PRIMARY KEY(person, device)
);
-- Lo que dice el `SignedProfile` de alguien, cuando no es lo que se ve. Lo que
-- se ve está siempre en `peers`.
CREATE TABLE IF NOT EXISTS first_profiles(
    person BLOB PRIMARY KEY,
    name TEXT NOT NULL,
    avatar BLOB,
    status INTEGER NOT NULL,
    status_text TEXT NOT NULL
);
-- Cómo llegar a los equipos con certificado.
CREATE TABLE IF NOT EXISTS addrs(
    device BLOB PRIMARY KEY,
    addr BLOB
) WITHOUT ROWID;
-- Sitios a los que llamar a una persona porque lo decía un código suyo.
CREATE TABLE IF NOT EXISTS hints(
    person BLOB NOT NULL,
    device BLOB NOT NULL,
    addr BLOB NOT NULL,
    PRIMARY KEY(person, device)
) WITHOUT ROWID;
-- Nombramientos y ceses que `roles` no puede guardar: los `MemberRole`
-- firmados desde otro equipo del dueño.
CREATE TABLE IF NOT EXISTS role_sets(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    author BLOB NOT NULL,
    at INTEGER NOT NULL,
    admin INTEGER NOT NULL,
    seen BLOB NOT NULL,
    base BLOB NOT NULL,
    PRIMARY KEY(log, member, author, at)
) WITHOUT ROWID;
-- Declaraciones ya comprobadas, tal como llegaron, para pasárselas a otros.
-- `log`: el registro del que habla, si solo interesa a quien lo comparte.
-- De cada equipo hay como mucho un certificado, una baja y un corte por
-- registro: lo que las repita no se guarda ni se reenvía.
-- `via`: quién me la contó, para que nadie llene el disco él solo.
CREATE TABLE IF NOT EXISTS claims(
    id BLOB PRIMARY KEY,
    person BLOB NOT NULL,
    root BLOB NOT NULL,
    kind INTEGER NOT NULL,
    device BLOB,
    log BLOB,
    data BLOB NOT NULL,
    via BLOB
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS claims_person ON claims(person, kind);
CREATE INDEX IF NOT EXISTS claims_via ON claims(via);
-- Equipos dados de baja. Se apuntan aunque el alta no haya llegado: la baja
-- gana siempre. `cuts`: el último evento suyo que vale en cada registro.
CREATE TABLE IF NOT EXISTS revoked(
    person BLOB NOT NULL,
    root BLOB NOT NULL,
    device BLOB NOT NULL,
    PRIMARY KEY(person, root, device)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cuts(
    person BLOB NOT NULL,
    root BLOB NOT NULL,
    device BLOB NOT NULL,
    log BLOB NOT NULL,
    seq INTEGER NOT NULL,
    -- Huella de sus eventos hasta ese.
    digest BLOB NOT NULL,
    PRIMARY KEY(person, root, device, log)
) WITHOUT ROWID;
-- Eventos de un equipo dado de baja que cuadran con esa huella y aún no
-- tengo: son los únicos suyos que se admiten.
CREATE TABLE IF NOT EXISTS vouched(id BLOB PRIMARY KEY) WITHOUT ROWID;
-- Claves con las que se cifra el contenido de cada registro. Cada autor
-- usa las suyas (mine = 1) y las cambia cada cierto tiempo.
CREATE TABLE IF NOT EXISTS epochs(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    key BLOB NOT NULL,
    created INTEGER NOT NULL,
    mine INTEGER NOT NULL DEFAULT 0,
    uses INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
-- Eventos guardados cuyo contenido aún no se pudo aplicar: falta la clave
-- de su época (epoch) o dependen de otro que está en esa situación.
-- `due`: si espera a su hora (llegó con mucho adelanto), desde cuándo vale.
-- Hasta entonces no se vuelve a mirar.
CREATE TABLE IF NOT EXISTS pending(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL,
    epoch BLOB,
    due INTEGER
);
-- Adjuntos de mensajes que siguen guardados, aunque ahora no se vean (su
-- canal dejó de valer, por ejemplo): no se borran del disco. Solo salen al
-- borrar de verdad el mensaje o el servidor.
CREATE TABLE IF NOT EXISTS kept_files(
    file_id BLOB NOT NULL,
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    PRIMARY KEY(file_id, message)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS kept_files_message ON kept_files(message);
-- De lo que está en `pending`, lo que espera a un canal que aún no tengo: así
-- solo se reintenta cuando ese canal llega.
CREATE TABLE IF NOT EXISTS pending_channels(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL
);
-- Tareas de la lista de cada canal. `edited` y `assigned` son la hora del
-- último cambio de texto y de persona, para que quede el más reciente.
CREATE TABLE IF NOT EXISTS tasks(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    assignee BLOB NOT NULL,
    title TEXT NOT NULL,
    note TEXT NOT NULL,
    ts INTEGER NOT NULL,
    edited INTEGER NOT NULL,
    assigned INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS tasks_place ON tasks(log, channel, ts);
-- Lo último que dijo cada uno de si una tarea está hecha. Se guarda aunque
-- la tarea aún no haya llegado; solo cuenta lo que diga quien la tiene
-- asignada o quien la creó.
CREATE TABLE IF NOT EXISTS task_marks(
    log BLOB NOT NULL,
    task BLOB NOT NULL,
    author BLOB NOT NULL,
    done INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(task, author)
) WITHOUT ROWID;
-- Artículos de la wiki de cada canal. `edited` es la hora del texto actual:
-- distingue una redacción de la siguiente.
CREATE TABLE IF NOT EXISTS wiki(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    ts INTEGER NOT NULL,
    edited INTEGER NOT NULL,
    -- Una skill guarda aparte los espacios que rodean su texto.
    skill INTEGER NOT NULL DEFAULT 0,
    lead TEXT NOT NULL DEFAULT '',
    trail TEXT NOT NULL DEFAULT ''
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS wiki_place ON wiki(log, channel);
-- Lo último que opinó cada uno de un artículo (1 lo valida, -1 lo marca
-- como falso) y de qué redacción lo dijo. Se guarda aunque el artículo aún
-- no haya llegado.
CREATE TABLE IF NOT EXISTS wiki_votes(
    log BLOB NOT NULL,
    article BLOB NOT NULL,
    author BLOB NOT NULL,
    rev INTEGER NOT NULL,
    vote INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(article, author)
) WITHOUT ROWID;
-- Eventos del calendario de cada canal. `secret` es la clave con la que
-- llegó, si es solo para unas personas; `first`, el evento que lo creó.
CREATE TABLE IF NOT EXISTS calendar(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    title TEXT NOT NULL,
    note TEXT NOT NULL,
    starts INTEGER NOT NULL,
    ends INTEGER NOT NULL,
    all_day INTEGER NOT NULL,
    color INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    secret BLOB,
    first BLOB NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS calendar_place ON calendar(log, channel, starts);
-- Claves de contenidos reservados a unas personas (`Private`) que tengo.
CREATE TABLE IF NOT EXISTS secrets(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    key BLOB NOT NULL,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
-- A quién va dirigido lo cifrado con cada una: solo a ellos se les da.
CREATE TABLE IF NOT EXISTS secret_members(
    log BLOB NOT NULL,
    secret BLOB NOT NULL,
    member BLOB NOT NULL,
    PRIMARY KEY(log, secret, member)
) WITHOUT ROWID;
-- Contenidos reservados que tengo guardados sin su clave. Si no son para
-- mí, se quedan así.
CREATE TABLE IF NOT EXISTS private_waiting(
    log BLOB NOT NULL,
    event BLOB NOT NULL,
    secret BLOB NOT NULL,
    PRIMARY KEY(log, event)
) WITHOUT ROWID;
-- Artefactos activados en cada canal (el tablero, por ahora).
CREATE TABLE IF NOT EXISTS artifacts(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    kind TEXT NOT NULL,
    PRIMARY KEY(log, channel, kind)
) WITHOUT ROWID;
-- Elementos del tablero de cada canal. De cada uno queda el último cambio,
-- también cuando ese cambio fue quitarlo.
CREATE TABLE IF NOT EXISTS board(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    id BLOB NOT NULL,
    data TEXT NOT NULL,
    ts INTEGER NOT NULL,
    author BLOB NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, channel, id)
) WITHOUT ROWID;
-- Lo que estoy escribiendo y aún no he enviado. No sale de aquí. Lo que no
-- tiene valor va vacío y no nulo: dos nulos no chocan en una clave.
CREATE TABLE IF NOT EXISTS drafts(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    thread BLOB NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    caret INTEGER NOT NULL,
    reply_to BLOB,
    PRIMARY KEY(log, channel, thread, kind)
);
-- Eventos guardados que esta versión no sabe leer; se reintentan al arrancar.
CREATE TABLE IF NOT EXISTS unknown(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL
);
";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnProfile {
    pub name: String,
    pub avatar: Option<Id32>,
    pub status: u8,
    pub status_text: String,
}

/// Adelanto con el que aún se enseña un perfil. Hasta el doble se guarda sin
/// enseñarlo, por si es mi reloj el que va atrasado; con más, no se guarda: si
/// no, un equipo con la hora mal puesta no podría corregirlo al arreglarla.
pub const PROFILE_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

impl OwnProfile {
    /// De las columnas `name, avatar, status, status_text`.
    fn read(r: &rusqlite::Row) -> rusqlite::Result<OwnProfile> {
        Ok(OwnProfile {
            name: r.get(0)?,
            avatar: r.get(1)?,
            status: r.get(2)?,
            status_text: r.get(3)?,
        })
    }
}

/// Estado que se muestra de otra persona: quien no está conectado o eligió
/// ser invisible aparece desconectado y sin frase de estado.
fn presence(connected: bool, status: u8, text: String) -> (bool, &'static str, String) {
    if connected && status != STATUS_INVISIBLE {
        (true, status_name(status), text)
    } else {
        (false, "offline", String::new())
    }
}

/// Huellas de todas las imágenes en uso.
/// De los demás, solo la foto que se ve. De mi cuenta (`?1`), todas las que
/// valen: si doy de baja un equipo puede hacer falta volver a una.
const REFERENCED_BLOBS: &str = "SELECT avatar AS hash FROM peers WHERE avatar IS NOT NULL
     UNION SELECT icon FROM logs WHERE icon IS NOT NULL
     UNION SELECT avatar FROM first_profiles WHERE person = ?1 AND avatar IS NOT NULL
     UNION SELECT d.avatar FROM device_profiles d
        WHERE d.person = ?1 AND d.avatar IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM revoked r WHERE r.person = d.person AND r.device = d.device)";

/// Columna que da la huella de una imagen solo si ya está descargada.
fn if_present(column: &str) -> String {
    format!("(SELECT hash FROM blobs WHERE hash = {column})")
}

/// Cuántos eventos de un servidor pueden esperar a la vez a un canal que
/// aún no ha llegado. Lo que no cabe no se guarda: se rechaza como antes,
/// para que se vuelva a pedir. Así nadie hace la espera lenta y no se
/// pierde nada.
const MAX_WAITING: i64 = 500;
/// Lo mismo, de cada autor: que uno solo no ocupe el hueco de todos.
const MAX_WAITING_AUTHOR: i64 = 50;

/// Cuántos eventos de cada autor pueden esperar a la vez a su hora en un
/// servidor o conversación (llegan con más de 48 horas de adelanto). Lo que
/// no cabe no se guarda: se vuelve a pedir cuando venza lo que espera. Así
/// nadie llena la espera con cosas fechadas dentro de un año.
///
/// No hay tope de todos juntos: unos pocos equipos con la hora adelantada a
/// propósito lo llenarían, y entonces se rechazaría lo de cualquiera con el
/// reloj algo adelantado. Con el tope de cada autor, lo de uno no quita sitio
/// a los demás. Lo que se guarda de más crece con los autores, no sin límite:
/// para tener más sitio hay que tener más equipos dentro.
const MAX_EARLY_AUTHOR: i64 = 50;

/// Cada cuánto cambia un autor la clave con la que cifra en un registro.
const EPOCH_MAX_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const EPOCH_MAX_USES: i64 = 1000;

const KIND_DM: i64 = 0;
const KIND_SERVER: i64 = 1;

/// Qué pasó con una declaración sobre una cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Learned {
    /// Es nueva y vale. `gone`: el equipo que se da de baja, cuya conexión
    /// hay que cortar. `author`: de quién se puede comprobar ya lo que firma.
    New {
        gone: Option<DeviceId>,
        author: Option<AuthorId>,
    },
    Known,
    /// Falta la principal que la firma. Volverá a llegar.
    Waiting,
    /// Otra principal para alguien que ya tenía una. Se guarda sin usarla.
    Conflict,
    Rejected,
}

/// Resultado de intentar incorporar un evento.
#[derive(Debug)]
pub enum Ingest {
    Applied(Applied),
    /// Ya lo teníamos.
    Duplicate,
    /// Falta algo anterior (un hueco en la secuencia, el alta del autor como
    /// miembro o el canal). Conviene pedir una sincronización.
    NotReady,
    Rejected,
    /// Es de un equipo dado de baja, con un número que sí vale. Entra solo
    /// si él y los que faltan hasta el corte cuadran con su huella.
    Held { last: u64 },
}

#[derive(Debug)]
pub struct Applied {
    /// El evento dio de alta un registro que no conocíamos.
    pub new_log: bool,
    /// Falso si se guardó pero su contenido no era válido y se ignoró, o
    /// si aún no se pudo descifrar.
    pub effective: bool,
    /// Contenido en claro, cuando el evento iba cifrado y se pudo leer.
    pub content: Option<Payload>,
    /// Época cuya clave hace falta para leer este evento.
    pub pending_epoch: Option<EpochId>,
    /// El evento es de una versión más nueva y no se pudo leer.
    pub unknown: bool,
    /// Clave de una época recién creada al escribir este evento; hay que
    /// dársela a los demás miembros.
    pub new_epoch: Option<Key>,
    /// Qué cambió, si se recalculó con este evento. En una caja: casi
    /// nunca hay.
    pub changes: Option<Box<Changes>>,
    /// Sus órdenes se recalculan al acabar la tanda.
    pub deferred: bool,
    /// Su número en `events`.
    pub n: i64,
}

/// Lo que dejó una tanda en un servidor.
#[derive(Debug, Clone)]
pub struct BatchDone {
    pub log: Id32,
    /// Qué cambió, si cambió algo.
    pub changes: Option<Changes>,
    /// Las órdenes de la tanda que valen, en orden de llegada.
    pub valid: Vec<Event>,
}

/// Lo que cambió al recalcular las órdenes de un servidor. Lo que hace el
/// nodo (avisos, llamadas, archivos) depende de esto, no del evento que
/// llegó: el estado puede cambiar por otro evento.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    /// Quién ha entrado, sin contarme a mí.
    pub joined: Vec<Id32>,
    /// Quién ha quedado fuera, sin contarme a mí.
    pub left: Vec<Id32>,
    /// Si yo he entrado (`Some(true)`) o he quedado fuera (`Some(false)`).
    pub me: Option<bool>,
    /// Si quedé fuera por una expulsión o un veto, no por salir yo.
    pub expelled: bool,
    /// Canales que han dejado de valer.
    pub channels_gone: Vec<ChannelId>,
    /// Si algún canal ha empezado a valer.
    pub channels_new: bool,
    /// Si el servidor se ha eliminado o escondido.
    pub deleted: bool,
    /// Si el dueño lo ha eliminado de verdad, que no tiene vuelta atrás: lo
    /// suyo ya no está guardado y sus adjuntos pueden irse del disco.
    pub erased: bool,
    /// El dueño nuevo, si ha cambiado.
    pub owner: Option<Id32>,
}

/// Desde cuándo cuenta un @ que nadie eligió: después de cualquier fecha.
const DERIVED_SINCE: i64 = 1 << 52;

/// Marca de que mi @ salió de mi nombre y no lo elegí yo.
const HANDLE_AUTO: &str = "handle_auto";
/// Ajuste donde se guarda el @ que elegí.
const OWN_HANDLE: &str = "handle";

/// Con qué @ se ve a alguien en un servidor.
#[derive(Debug, Clone)]
pub struct HandleInfo {
    /// El que eligió, o el que sale de su nombre.
    pub base: String,
    /// El que vale en el servidor: el suyo o el que le puso el dueño.
    pub handle: String,
    /// Otro miembro lo tenía antes.
    pub clash: bool,
    /// Se lo puso el dueño.
    pub fixed: bool,
}

impl HandleInfo {
    /// Como se enseña: con la marca de su clave si está repetido.
    pub fn shown(&self, id: &Id32) -> String {
        if self.clash {
            format!("{}#{}", self.handle, handle_suffix(id))
        } else {
            self.handle.clone()
        }
    }
}

/// Una tarea, para decidir qué se puede hacer con ella.
pub struct TaskInfo {
    pub channel: ChannelId,
    pub author: Id32,
    pub assignee: Id32,
    pub title: String,
    pub note: String,
    pub done: bool,
    /// Quién dijo lo último de si está hecha.
    pub marked_by: Option<Id32>,
}

/// Un artículo de la wiki, para decidir qué se puede hacer con él.
pub struct WikiInfo {
    pub channel: ChannelId,
    pub author: Id32,
    pub title: String,
    /// El texto entero; el de una skill, con los espacios de los extremos.
    pub body: String,
    pub skill: bool,
    /// La hora del texto actual: a esa redacción se refieren los votos.
    pub edited: u64,
}

/// Resultado de aplicar un evento de mensajería.
enum Outcome {
    Applied,
    /// No era válido o no cambió nada.
    Ignored,
    /// El mensaje al que se refiere no está.
    NoTarget,
    /// Falta algo anterior, como el canal.
    NotReady,
    /// Su archivo pasa del máximo que el servidor tenía entonces. Espera,
    /// por si el cambio que lo permite aún no ha llegado.
    TooBig,
}

/// Qué hacer con el contenido de un evento que se va a guardar.
enum Step {
    Done {
        effective: bool,
        content: Option<Payload>,
    },
    /// Se guarda, pero su contenido queda a la espera.
    Pending(Option<EpochId>),
    /// Llega con mucho adelanto: se guarda y espera hasta esa hora, si su
    /// autor no tiene ya demasiado esperando (ver `MAX_EARLY_AUTHOR`).
    Early(u64),
    /// Se guarda sin leer: es de una versión más nueva.
    Unknown,
    /// Le falta el canal, si se sabe cuál.
    NotReady(Option<ChannelId>),
    /// Tendría que esperar y no cabe: no se guarda, y se vuelve a pedir.
    /// Lleva el canal que le falta, si se sabe cuál.
    Full(Option<ChannelId>),
}

/// Una invitación mía a un servidor.
#[derive(Debug, Clone)]
pub struct InviteRow {
    pub token: [u8; 16],
    pub created: u64,
    pub expires: Option<u64>,
    pub max_uses: Option<u32>,
    pub uses: u32,
    /// Se anuló al quitar un equipo.
    pub voided: bool,
}

/// Dónde se escribe un borrador. El perfil no tiene chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftPlace<'a> {
    pub log: Option<Id32>,
    pub channel: Option<ChannelId>,
    /// El mensaje, la tarea o el artículo del que cuelga.
    pub thread: Option<Id32>,
    /// Qué es, si no es un mensaje.
    pub kind: Option<&'a str>,
}

#[derive(Debug, Clone)]
/// Un evento del calendario, tal como está guardado.
pub struct CalendarInfo {
    pub id: Id32,
    pub channel: ChannelId,
    pub author: Id32,
    pub title: String,
    pub note: String,
    pub start: u64,
    pub end: u64,
    pub all_day: bool,
    pub color: u8,
    /// La clave con la que llegó, si es solo para unas personas.
    pub secret: Option<EpochId>,
    /// A quién va dirigido, con su autor; vacío si es para todos.
    pub audience: Vec<Id32>,
}

pub struct LogInfo {
    pub is_server: bool,
    pub owner: Option<Id32>,
    pub peer: Option<Id32>,
}

pub struct Store {
    db: Connection,
    files: Option<FileStore>,
    /// Servidores de los que rechacé algo porque la espera estaba llena. Al
    /// hacerse sitio hay que volver a pedirlo: quien lo mandó no lo sabe.
    refused: HashSet<Id32>,
    /// Mientras se recibe una tanda: servidores con órdenes nuevas, que se
    /// recalculan una vez al acabarla.
    batch: Option<BTreeMap<Id32, Vec<(i64, Event)>>>,
}

/// Clave en el formato de SQLCipher para claves ya derivadas.
fn raw_key(key: &Key) -> Zeroizing<String> {
    Zeroizing::new(format!("x'{}'", hex(key)))
}

/// Si el archivo es una base SQLite sin cifrar.
#[cfg(not(target_family = "wasm"))]
fn is_plain_db(path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut head = [0u8; 16];
    match std::fs::File::open(path) {
        Ok(mut file) => Ok(file.read_exact(&mut head).is_ok() && &head == b"SQLite format 3\0"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Copia una base sin cifrar a una cifrada y la deja en su lugar.
#[cfg(not(target_family = "wasm"))]
fn encrypt_plain_db(path: &Path, key: &Key) -> Result<()> {
    let side = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    let tmp = side(".cifrando");
    let _ = std::fs::remove_file(&tmp);
    {
        let db = Connection::open(path)?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        db.execute(
            "ATTACH DATABASE ?1 AS cifrada KEY ?2",
            params![tmp.to_string_lossy(), &*raw_key(key)],
        )?;
        db.query_row("SELECT sqlcipher_export('cifrada')", [], |_| Ok(()))?;
        db.execute_batch("DETACH DATABASE cifrada")?;
    }
    std::fs::rename(&tmp, path)?;
    let _ = std::fs::remove_file(side("-wal"));
    let _ = std::fs::remove_file(side("-shm"));
    Ok(())
}

/// Lee la clave de la base de un archivo de la carpeta del perfil, creándolo
/// en el primer arranque. Solo protege si esa carpeta no se copia entera;
/// es el recurso para cuando no hay un llavero del sistema.
#[cfg(not(target_family = "wasm"))]
pub fn file_key(dir: &Path) -> Result<Key> {
    let path = dir.join("db.key");
    match std::fs::read(&path) {
        Ok(bytes) => {
            return bytes
                .try_into()
                .map_err(|_| Error::Invalid("el archivo de la clave está dañado"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if has_encrypted_db(dir)? {
        return Err(Error::Invalid(
            "falta la clave de la base de datos de este perfil",
        ));
    }
    let key: Key = crypto::random();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(&path)?.write_all(&key)?;
    Ok(key)
}

/// Si en la carpeta hay una base ya cifrada.
#[cfg(not(target_family = "wasm"))]
pub fn has_encrypted_db(dir: &Path) -> Result<bool> {
    let path = dir.join("friendzz.db");
    Ok(path.exists() && std::fs::metadata(&path)?.len() > 0 && !is_plain_db(&path)?)
}

impl Store {
    /// Abre la base. Con `key` queda cifrada en disco (SQLCipher); una base
    /// anterior sin cifrar se convierte en el momento.
    pub fn open(path: &Path, key: Option<&Key>) -> Result<Self> {
        // En el navegador no hay bases de versiones anteriores sin cifrar.
        #[cfg(not(target_family = "wasm"))]
        if let Some(key) = key
            && is_plain_db(path)?
        {
            encrypt_plain_db(path, key)?;
        }
        let db = Connection::open(path)?;
        if let Some(key) = key {
            db.pragma_update(None, "key", &*raw_key(key))?;
        }
        // La clave no se comprueba hasta la primera lectura.
        db.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|_| {
                Error::Invalid("no se pudo abrir la base de datos: la clave no coincide")
            })?;
        // El almacenamiento del navegador no admite WAL.
        db.pragma_update(
            None,
            "journal_mode",
            if cfg!(target_family = "wasm") { "TRUNCATE" } else { "WAL" },
        )?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        if to_update(&db)? {
            crate::progress::report(0, 0);
        }
        // De una vez: cada cambio por su cuenta espera al disco.
        // Y si se corta, la base queda como estaba.
        let up = db.unchecked_transaction()?;
        db.execute_batch(SCHEMA)?;
        // Lo que dejó una versión anterior que no conocía `pending_channels`:
        // filas de eventos que ya no esperan, y que ocuparían la espera.
        db.execute(
            "DELETE FROM pending_channels WHERE n NOT IN (SELECT n FROM pending)",
            [],
        )?;
        // Bases creadas antes de que existieran las respuestas y la edición.
        let migrated: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'reply_to'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !migrated {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN reply_to BLOB;
                 ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // Bases creadas antes de que existieran las fotos.
        let has_avatars: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'avatar'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_avatars {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN avatar BLOB;
                 ALTER TABLE logs ADD COLUMN icon BLOB;",
            )?;
        }
        // Bases creadas antes de que existieran los estados.
        let has_status: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'status'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_status {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN status INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE peers ADD COLUMN status_text TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Bases creadas antes de las firmas post-cuánticas.
        let has_pq: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'pq_key'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_pq {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN pq_key BLOB;
                 ALTER TABLE peers ADD COLUMN pq_pin BLOB;
                 ALTER TABLE peers ADD COLUMN profile_pq_sig BLOB;
                 ALTER TABLE events ADD COLUMN pq_sig BLOB;",
            )?;
        }
        // Bases creadas antes de los archivos adjuntos.
        let has_files: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'file'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_files {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN file BLOB;
                 ALTER TABLE messages ADD COLUMN file_id BLOB;",
            )?;
        }
        // Bases creadas antes de los canales de voz.
        let has_kinds: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('channels') WHERE name = 'kind'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_kinds {
            db.execute_batch("ALTER TABLE channels ADD COLUMN kind INTEGER NOT NULL DEFAULT 0;")?;
        }
        // Bases creadas antes de los canales de vídeo.
        let has_video: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('channels') WHERE name = 'video'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_video {
            db.execute_batch("ALTER TABLE channels ADD COLUMN video INTEGER NOT NULL DEFAULT 0;")?;
        }
        // Bases creadas antes de que un código pudiera decir que no se llame
        // al primer equipo de quien invita.
        let has_first: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('pending_joins') WHERE name = 'first'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_first {
            db.execute_batch(
                "ALTER TABLE pending_joins ADD COLUMN first INTEGER NOT NULL DEFAULT 1;",
            )?;
        }
        // Bases creadas antes de las skills de la wiki.
        let has_skills: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('wiki') WHERE name = 'skill'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_skills {
            db.execute_batch(
                "ALTER TABLE wiki ADD COLUMN skill INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE wiki ADD COLUMN lead TEXT NOT NULL DEFAULT '';
                 ALTER TABLE wiki ADD COLUMN trail TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Bases creadas antes de la vista de multimedia: el tipo de cada
        // adjunto se saca una vez de lo ya guardado.
        let has_file_kinds: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'file_kind'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_file_kinds {
            db.execute_batch("ALTER TABLE messages ADD COLUMN file_kind INTEGER;")?;
            {
                let mut q = db.prepare("SELECT id, file FROM messages WHERE file IS NOT NULL")?;
                let mut set = db.prepare("UPDATE messages SET file_kind = ?2 WHERE id = ?1")?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let (id, raw): (Id32, Vec<u8>) = (r.get(0)?, r.get(1)?);
                    if let Ok(file) = postcard::from_bytes::<FileRef>(&raw) {
                        set.execute(params![id, file_kind(&file)])?;
                    }
                }
            }
        }
        // Bases creadas antes de los ajustes de servidor.
        for (table, column, decl) in [
            ("logs", "description", "TEXT NOT NULL DEFAULT ''"),
            ("logs", "gone", "INTEGER NOT NULL DEFAULT 0"),
            ("channels", "pos", "INTEGER"),
            ("channels", "deleted", "INTEGER NOT NULL DEFAULT 0"),
            ("member_times", "kick", "BLOB"),
            ("logs", "invites_closed", "INTEGER NOT NULL DEFAULT 0"),
            ("logs", "invites_ts", "INTEGER NOT NULL DEFAULT 0"),
            // El dueño eliminó el servidor.
            ("logs", "deleted", "INTEGER NOT NULL DEFAULT 0"),
            // Desde cuándo lo escondió un borrado sin palabras.
            ("logs", "hidden", "INTEGER NOT NULL DEFAULT 0"),
            // Cuándo se vetó a alguien y cuándo se le levantó el veto.
            ("member_times", "ban", "INTEGER NOT NULL DEFAULT 0"),
            ("member_times", "unban", "INTEGER NOT NULL DEFAULT 0"),
            ("invites", "created", "INTEGER NOT NULL DEFAULT 0"),
            ("invites", "expires", "INTEGER"),
            ("invites", "max_uses", "INTEGER"),
            ("invites", "uses", "INTEGER NOT NULL DEFAULT 0"),
            // Bases de pruebas de este paso, de antes de mirar la hora en las
            // órdenes sin lista. Se rellena al recalcular.
            ("kept", "before_ts", "INTEGER NOT NULL DEFAULT 0"),
            // Lo que espera a su hora, y hasta cuándo.
            ("pending", "due", "INTEGER"),
        ] {
            let has: bool = db.query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
                [column],
                |r| Ok(r.get::<_, i64>(0)? > 0),
            )?;
            if !has {
                db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
            }
        }
        // Va después de añadir la columna a las bases anteriores.
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS pending_due ON pending(log, due) WHERE due IS NOT NULL;",
        )?;
        // Bases creadas antes de los stickers.
        let has_packs: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'pack_id'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_packs {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN pack BLOB;
                 ALTER TABLE messages ADD COLUMN pack_id BLOB;",
            )?;
        }
        // Bases creadas antes de la pestaña de GIFs: se marcan una vez los
        // que ya hay.
        let has_gifs: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'gif'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_gifs {
            db.execute_batch("ALTER TABLE messages ADD COLUMN gif INTEGER;")?;
            {
                let mut q = db.prepare("SELECT id, file FROM messages WHERE file_kind = ?1")?;
                let mut set = db.prepare("UPDATE messages SET gif = 1 WHERE id = ?1")?;
                let mut rows = q.query([FILE_IMAGE])?;
                while let Some(r) = rows.next()? {
                    let (id, raw): (Id32, Vec<u8>) = (r.get(0)?, r.get(1)?);
                    if postcard::from_bytes::<FileRef>(&raw).is_ok_and(|f| f.is_gif()) {
                        set.execute(params![id])?;
                    }
                }
            }
        }
        // Bases creadas antes de las encuestas.
        let has_polls: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'poll'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_polls {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN poll BLOB;
                 ALTER TABLE messages ADD COLUMN poll_closed INTEGER;",
            )?;
        }
        // Bases creadas antes de poder alojar un servidor en un equipo.
        let has_host: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('logs') WHERE name = 'host'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_host {
            db.execute_batch("ALTER TABLE logs ADD COLUMN host BLOB;")?;
        }
        // Invitaciones de otros miembros, que guarda el equipo que aloja.
        let has_by: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('invites') WHERE name = 'by'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_by {
            db.execute_batch("ALTER TABLE invites ADD COLUMN by BLOB;")?;
        }
        // Bases creadas antes de saber desde qué equipo se hizo cada una. Las
        // de entonces son del primero de su persona.
        let has_device: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('invites') WHERE name = 'device'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_device {
            db.execute_batch("ALTER TABLE invites ADD COLUMN device BLOB;")?;
        }
        // Bases creadas antes de poder anular las que conocía un equipo dado
        // de baja.
        let has_voided: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('invites') WHERE name = 'voided'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_voided {
            db.execute_batch(
                "ALTER TABLE invites ADD COLUMN voided INTEGER NOT NULL DEFAULT 0;
                 INSERT OR IGNORE INTO hosted(log, device)
                     SELECT id, host FROM logs WHERE host IS NOT NULL;",
            )?;
        }
        // Bases creadas antes de las conversaciones dentro de un mensaje.
        let has_threads: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'thread'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_threads {
            db.execute_batch("ALTER TABLE messages ADD COLUMN thread BLOB;")?;
        }
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_thread ON messages(thread, ts)
                 WHERE thread IS NOT NULL;",
        )?;
        // El segundo índice responde a la vista de multimedia sin tocar los
        // mensajes: contar por tipo y listar un tipo por fecha.
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_file ON messages(file_id) WHERE file_id IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_media ON messages(log, channel, file_kind, ts, id)
                 WHERE file_kind IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_pack ON messages(pack_id) WHERE pack_id IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_gif ON messages(ts) WHERE gif = 1;",
        )?;
        up.commit()?;
        // Bases de antes de las huellas y de la hora de llegada: se apuntan una
        // vez.
        fill_arrivals(&db)?;
        // Una base nueva no tiene órdenes ni contenido que recoger.
        db.execute(
            "INSERT OR IGNORE INTO meta(key, value)
             SELECT 'orders_filled', X'31' WHERE NOT EXISTS(SELECT 1 FROM events)",
            [],
        )?;
        db.execute(
            "INSERT OR IGNORE INTO meta(key, value)
             SELECT 'targets_filled', X'31' WHERE NOT EXISTS(SELECT 1 FROM events)",
            [],
        )?;
        let store = Store { db, files: None, refused: HashSet::new(), batch: None };
        // Bases creadas antes de la pestaña de enlaces: los de los mensajes
        // ya guardados se recogen una vez.
        if !store.flag(LINKS_INDEXED)? {
            let tx = store.db.unchecked_transaction()?;
            {
                let mut q = tx.prepare(
                    "SELECT id, log, channel, ts, text FROM messages WHERE text LIKE '%.%'",
                )?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let (id, log, channel): (Id32, Id32, ChannelId) =
                        (r.get(0)?, r.get(1)?, r.get(2)?);
                    let (ts, text): (i64, String) = (r.get(3)?, r.get(4)?);
                    set_links(&tx, &id, &log, &channel, ts, &text)?;
                }
            }
            tx.commit()?;
            store.set_flag(LINKS_INDEXED, true)?;
        }
        // Bases de antes de guardar aparte los adjuntos: los de los mensajes
        // que hay se apuntan una vez.
        if !store.flag(FILES_KEPT)? {
            store.db.execute_batch(
                "INSERT OR IGNORE INTO kept_files(file_id, log, message)
                     SELECT file_id, log, id FROM messages WHERE file_id IS NOT NULL;
                 INSERT OR IGNORE INTO kept_files(file_id, log, message)
                     SELECT pack_id, log, id FROM messages WHERE pack_id IS NOT NULL;",
            )?;
            store.set_flag(FILES_KEPT, true)?;
        }
        // Bases de antes de que se guardara lo leído: lo que ya había se da
        // por leído, en vez de avisar de todo el historial.
        if !store.flag(READS_STARTED)? {
            store.db.execute(
                "INSERT OR IGNORE INTO reads(log, channel, n)
                 SELECT DISTINCT log, channel, (SELECT COALESCE(MAX(n), 0) FROM events)
                 FROM messages",
                [],
            )?;
            store.set_flag(READS_STARTED, true)?;
        }
        Ok(store)
    }

    /// Dónde están los archivos adjuntos, para saber cuáles hay ya.
    pub fn set_files(&mut self, files: FileStore) {
        self.files = Some(files);
    }

    // ── Archivos adjuntos ───────────────────────────────────────────────

    /// El adjunto con esa huella. Con `peer`, solo si le corresponde: tiene
    /// que estar en un mensaje de un registro que compartimos.
    pub fn file_for(&self, id: &Id32, peer: Option<&Id32>) -> Result<Option<(Id32, FileRef)>> {
        let shared = peer.map(|p| self.shared_logs(p)).transpose()?;
        let mut q = self
            .db
            .prepare("SELECT log, file FROM messages WHERE file_id = ?1")?;
        let rows = q.query_map([id], |r| {
            Ok((r.get::<_, Id32>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        for row in rows {
            let (log, raw) = row?;
            if shared.as_ref().is_none_or(|logs| logs.contains(&log))
                && let Ok(file) = postcard::from_bytes::<FileRef>(&raw)
            {
                return Ok(Some((log, file)));
            }
        }
        // La lista de un pack del que hay algún sticker en un mensaje, o
        // uno de sus stickers si tengo el pack.
        let mut q = self.db.prepare(
            "SELECT log, pack, NULL FROM messages WHERE pack_id = ?1
             UNION ALL
             SELECT m.log, NULL, f.file FROM pack_files f
                 JOIN messages m ON m.pack_id = f.pack WHERE f.file_id = ?1",
        )?;
        let mut rows = q.query([id])?;
        while let Some(r) = rows.next()? {
            let log: Id32 = r.get(0)?;
            if !shared.as_ref().is_none_or(|logs| logs.contains(&log)) {
                continue;
            }
            let file = match (r.get::<_, Option<Vec<u8>>>(1)?, r.get::<_, Option<Vec<u8>>>(2)?) {
                (Some(pack), _) => postcard::from_bytes::<PackRef>(&pack).ok().map(|p| p.file()),
                (_, Some(file)) => postcard::from_bytes::<FileRef>(&file).ok(),
                _ => None,
            };
            if let Some(file) = file {
                return Ok(Some((log, file)));
            }
        }
        // Mis packs, aunque no haya enviado nada de ellos: solo para mí.
        if peer.is_none() {
            let pack: Option<Vec<u8>> = self
                .db
                .query_row("SELECT ref FROM packs WHERE id = ?1", [id], |r| r.get(0))
                .optional()?;
            if let Some(pack) = pack.and_then(|raw| postcard::from_bytes::<PackRef>(&raw).ok()) {
                return Ok(Some(([0; 32], pack.file())));
            }
            let file: Option<Vec<u8>> = self
                .db
                .query_row(
                    "SELECT file FROM pack_files WHERE file_id = ?1 LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(file) = file.and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok()) {
                return Ok(Some(([0; 32], file)));
            }
            // Un GIF favorito cuyo mensaje ya no existe.
            let file: Option<Vec<u8>> = self
                .db
                .query_row("SELECT file FROM gif_favs WHERE file_id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(file) = file.and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok()) {
                return Ok(Some(([0; 32], file)));
            }
        }
        Ok(None)
    }

    // ── GIFs ────────────────────────────────────────────────────────────

    /// Mis GIFs favoritos y, después, los últimos que han pasado por mis
    /// chats, cada uno una sola vez.
    pub fn gifs(&self, limit: u32) -> Result<Vec<GifView>> {
        let mut q = self.db.prepare(
            "SELECT file, 1, ts FROM gif_favs
             UNION ALL
             SELECT file, 0, MAX(ts) FROM messages
                 WHERE gif = 1 AND file_id NOT IN (SELECT file_id FROM gif_favs)
                 GROUP BY file_id
             ORDER BY 2 DESC, 3 DESC LIMIT ?1",
        )?;
        let rows = q.query_map([limit], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)? != 0))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, favorite) = row?;
            if let Ok(file) = postcard::from_bytes::<FileRef>(&raw) {
                out.push(GifView {
                    file: self.file_view(file, true),
                    favorite,
                });
            }
        }
        Ok(out)
    }

    pub fn set_gif_favorite(&self, file: &FileRef, on: bool, now: u64) -> Result<()> {
        if on {
            self.db.execute(
                "INSERT OR IGNORE INTO gif_favs(file_id, file, ts) VALUES(?1, ?2, ?3)",
                params![
                    file.id,
                    postcard::to_stdvec(file).expect("serializar adjunto"),
                    now as i64
                ],
            )?;
        } else {
            self.db
                .execute("DELETE FROM gif_favs WHERE file_id = ?1", [file.id])?;
        }
        Ok(())
    }

    /// `trusted`: si lo de quien lo envió se descarga y se enseña solo.
    fn file_view(&self, f: FileRef, trusted: bool) -> FileView {
        FileView {
            trusted,
            id: hex(&f.id),
            kind: f.kind(),
            thumb: thumb_mime(&f.thumb)
                .map(|mime| format!("data:{mime};base64,{}", BASE64.encode(&f.thumb))),
            ready: self.files.as_ref().is_some_and(|s| s.has(&f.id)),
            name: f.name,
            mime: f.mime,
            size: f.size,
            width: f.width,
            height: f.height,
        }
    }

    // ── Packs de stickers ───────────────────────────────────────────────

    /// Mis packs y los que he guardado, del más antiguo al más nuevo.
    pub fn packs(&self) -> Result<Vec<StickerPackView>> {
        let mut q = self
            .db
            .prepare("SELECT id, ref, mine, ready FROM packs ORDER BY ts, id")?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, Id32>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)? != 0,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, raw, mine, ready) = row?;
            let Ok(pack) = postcard::from_bytes::<PackRef>(&raw) else {
                continue;
            };
            let stickers = self
                .pack_files(&id)?
                .into_iter()
                .map(|f| StickerView {
                    id: hex(&f.id),
                    ready: self.files.as_ref().is_some_and(|s| s.has(&f.id)),
                    name: f.name,
                    width: f.width,
                    height: f.height,
                })
                .collect();
            out.push(StickerPackView {
                id: hex(&id),
                name: pack.name,
                mine,
                ready,
                stickers,
            });
        }
        Ok(out)
    }

    /// Un pack que tengo: sus datos, si es mío y si ya llegó su lista.
    pub fn pack(&self, id: &Id32) -> Result<Option<(PackRef, bool, bool)>> {
        let row: Option<(Vec<u8>, i64, i64)> = self
            .db
            .query_row(
                "SELECT ref, mine, ready FROM packs WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, mine, ready)| {
            let pack = postcard::from_bytes::<PackRef>(&raw).ok()?;
            Some((pack, mine != 0, ready != 0))
        }))
    }

    pub fn pack_files(&self, id: &Id32) -> Result<Vec<FileRef>> {
        let mut q = self
            .db
            .prepare("SELECT file FROM pack_files WHERE pack = ?1 ORDER BY n")?;
        let rows = q.query_map([id], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(file) = postcard::from_bytes::<FileRef>(&row?) {
                out.push(file);
            }
        }
        Ok(out)
    }

    /// Guarda un pack. Con `replaces`, ocupa el sitio de otro (el mismo
    /// pack antes de cambiarlo). `stickers` falta mientras no llega la lista.
    pub fn put_pack(
        &mut self,
        pack: &PackRef,
        stickers: Option<&[FileRef]>,
        mine: bool,
        replaces: Option<&Id32>,
        now: u64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let mut ts = now as i64;
        if let Some(old) = replaces {
            let at: Option<i64> = tx
                .query_row("SELECT ts FROM packs WHERE id = ?1", [old], |r| r.get(0))
                .optional()?;
            ts = at.unwrap_or(ts);
            tx.execute("DELETE FROM packs WHERE id = ?1", [old])?;
            tx.execute("DELETE FROM pack_files WHERE pack = ?1", [old])?;
        }
        tx.execute(
            "INSERT INTO packs(id, ref, mine, ready, ts) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET ready = MAX(ready, excluded.ready)",
            params![
                pack.id,
                postcard::to_stdvec(pack).expect("serializar pack"),
                mine,
                stickers.is_some(),
                ts
            ],
        )?;
        if let Some(stickers) = stickers {
            tx.execute("DELETE FROM pack_files WHERE pack = ?1", [pack.id])?;
            for (n, file) in stickers.iter().enumerate() {
                tx.execute(
                    "INSERT INTO pack_files(pack, n, file_id, file) VALUES(?1, ?2, ?3, ?4)",
                    params![
                        pack.id,
                        n as i64,
                        file.id,
                        postcard::to_stdvec(file).expect("serializar sticker")
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_pack(&mut self, id: &Id32) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM packs WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM pack_files WHERE pack = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// El pack del sticker de un mensaje.
    pub fn message_pack(&self, log: &Id32, message: &Id32) -> Result<Option<PackRef>> {
        let raw: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT pack FROM messages WHERE log = ?1 AND id = ?2",
                params![log, message],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(raw.and_then(|raw| postcard::from_bytes(&raw).ok()))
    }

    /// Huellas de todos los archivos en uso: los adjuntos de los mensajes y
    /// los packs de stickers.
    pub fn file_ids(&self) -> Result<HashSet<Id32>> {
        let mut q = self.db.prepare(
            "SELECT file_id FROM messages WHERE file_id IS NOT NULL
             UNION SELECT pack_id FROM messages WHERE pack_id IS NOT NULL
             UNION SELECT file_id FROM kept_files
             UNION SELECT id FROM packs
             UNION SELECT file_id FROM gif_favs
             UNION SELECT file_id FROM pack_files",
        )?;
        let ids = q
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Adjuntos recientes de un registro que deberían descargarse solos y
    /// aún no están.
    ///
    /// Con `all`, todos los que faltan, sean lo que sean: es lo que guarda
    /// el equipo que aloja el servidor.
    pub fn wanted_files(&self, log: &Id32, all: bool, me: &Id32, now: u64) -> Result<Vec<Id32>> {
        let Some(files) = &self.files else {
            return Ok(Vec::new());
        };
        let mut q = self.db.prepare(
            "SELECT file, author FROM messages WHERE log = ?1 AND file IS NOT NULL
             ORDER BY ts DESC LIMIT ?2",
        )?;
        let limit: i64 = if all { -1 } else { 200 };
        let rows = q.query_map(params![log, limit], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Id32>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, author) = row?;
            if let Ok(file) = postcard::from_bytes::<FileRef>(&raw)
                && !files.has(&file.id)
                && (all || (file.auto_download() && self.trusts_images(log, &author, me, now)?))
            {
                out.push(file.id);
            }
        }
        // Lo que falta de los packs guardados a partir de este registro.
        let mut q = self.db.prepare(
            "SELECT DISTINCT p.id FROM packs p JOIN messages m ON m.pack_id = p.id
                 WHERE m.log = ?1 AND p.ready = 0
             UNION
             SELECT DISTINCT f.file_id FROM pack_files f JOIN messages m ON m.pack_id = f.pack
                 WHERE m.log = ?1",
        )?;
        let rows = q.query_map([log], |r| r.get::<_, Id32>(0))?;
        for row in rows {
            let id = row?;
            if !files.has(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    pub fn flag(&self, key: &str) -> Result<bool> {
        let value: Option<Vec<u8>> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(value.is_some_and(|v| v == [1]))
    }

    pub fn set_flag(&self, key: &str, on: bool) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, vec![on as u8]],
        )?;
        Ok(())
    }

    /// Las palabras de mi cuenta, mientras no diga que las ha apuntado: su
    /// azar y su idioma.
    pub fn pending_phrase(&self) -> Result<Option<(Zeroizing<[u8; 16]>, String)>> {
        Ok(self
            .db
            .query_row(
                "SELECT a.value, b.value FROM meta a, meta b
                 WHERE a.key = 'phrase' AND b.key = 'phrase_lang'",
                [],
                |r| Ok((Zeroizing::new(r.get(0)?), r.get(1)?)),
            )
            .optional()?)
    }

    pub fn set_pending_phrase(&mut self, entropy: &[u8], lang: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        for (key, value) in [("phrase", &entropy as &dyn ToSql), ("phrase_lang", &lang)] {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Ya las tiene apuntadas: aquí solo queda en qué idioma están.
    pub fn forget_phrase(&self, lang: &str) -> Result<()> {
        // Que no quede tampoco en las páginas libres de la base.
        self.db.execute_batch("PRAGMA secure_delete = ON;")?;
        self.db.execute("DELETE FROM meta WHERE key = 'phrase'", [])?;
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES('phrase_lang', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![lang],
        )?;
        Ok(())
    }

    /// Idioma de las palabras de mi cuenta.
    pub fn phrase_lang(&self) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'phrase_lang'", [], |r| r.get(0))
            .optional()?)
    }

    /// Semilla de la clave de firma post-cuántica, creada en el primer
    /// arranque.
    pub fn pq_seed(&mut self) -> Result<[u8; 32]> {
        let existing: Option<[u8; 32]> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'pq_seed'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(seed) = existing {
            return Ok(seed);
        }
        let seed: [u8; 32] = crypto::random();
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES('pq_seed', ?1)",
            params![seed],
        )?;
        Ok(seed)
    }

    /// Añade la firma post-cuántica a mis eventos anteriores a que
    /// existiera, para que los demás los sigan aceptando.
    pub fn resign_own(&mut self, me: &DeviceId, pq: &PqSigner) -> Result<()> {
        // Hasta dónde ya se miró: lo que se guarda después casi siempre la
        // trae, y mirarlo todo en cada arranque tarda con mucho historial.
        let from: i64 = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", params![PQ_SIGNED], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        let last: i64 = self.db.query_row("SELECT COALESCE(MAX(n), 0) FROM events", [], |r| r.get(0))?;
        let tx = self.db.transaction()?;
        {
            // `+author`: por número, no por el índice del autor.
            let mut q =
                tx.prepare("SELECT n, body FROM events WHERE n > ?2 AND +author = ?1 AND pq_sig IS NULL")?;
            let rows: Vec<(i64, Vec<u8>)> = q
                .query_map(params![me.0, from], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (n, body) in rows {
                tx.execute(
                    "UPDATE events SET pq_sig = ?1 WHERE n = ?2",
                    params![pq_sign_event(pq, &body), n],
                )?;
            }
        }
        // De vez en cuando, para no escribir en cada arranque.
        if last - from > 500 {
            set_pq_signed(&tx, last)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Clave post-cuántica con la que `id` firma, si ya conozco su perfil.
    pub fn pq_key(&self, id: &Id32) -> Result<Option<Vec<u8>>> {
        let key: Option<Option<Vec<u8>>> = self
            .db
            .query_row("SELECT pq_key FROM peers WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(key.flatten())
    }

    /// Fija la huella de la clave post-cuántica que debe tener `id`, tal
    /// como venía en su código. Devuelve falso si contradice lo que ya sé.
    pub fn set_pq_pin(&mut self, id: &Id32, pin: &Id32) -> Result<bool> {
        ensure_peer(&self.db, id)?;
        let (key, old): (Option<Vec<u8>>, Option<Id32>) = self.db.query_row(
            "SELECT pq_key, pq_pin FROM peers WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let known = key.map(|k| crate::event::pq_pin(&k)).or(old);
        if let Some(known) = known {
            return Ok(&known == pin);
        }
        self.db.execute(
            "UPDATE peers SET pq_pin = ?2 WHERE id = ?1",
            params![id, pin],
        )?;
        Ok(true)
    }

    /// Devuelve la clave secreta del perfil, creándola en el primer arranque.
    pub fn secret_key(&mut self) -> Result<SecretKey> {
        let existing: Option<[u8; 32]> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'secret'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(bytes) = existing {
            return Ok(SecretKey::from_bytes(&bytes));
        }
        let key = SecretKey::generate();
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES('secret', ?1)",
            params![key.to_bytes()],
        )?;
        Ok(key)
    }

    // ── Usuarios ────────────────────────────────────────────────────────

    /// Guarda un perfil si es más reciente que el que teníamos y no cambia
    /// la clave post-cuántica de su dueño: la primera que se conoce (o la
    /// que venía en su código) queda fijada. Devuelve si se guardó y si con
    /// él se conoció esa clave por primera vez.
    pub fn upsert_profile(&mut self, p: &SignedProfile) -> Result<(bool, bool)> {
        // Lo firma la clave de su primer equipo. Si está de baja, lo que diga
        // desde que lo sé ya no es de esa persona.
        if is_revoked(&self.db, &p.id, &DeviceId::first_of(&p.id))? {
            return Ok((false, false));
        }
        let known: Option<(i64, Option<Vec<u8>>, Option<Id32>)> = self
            .db
            .query_row(
                "SELECT profile_ts, pq_key, pq_pin FROM peers WHERE id = ?1",
                params![p.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let mut new_key = !p.pq_key.is_empty();
        if let Some((ts, key, pin)) = known {
            if p.ts as i64 <= ts {
                return Ok((false, false));
            }
            match (key, pin) {
                (Some(key), _) => {
                    if key != p.pq_key {
                        return Ok((false, false));
                    }
                    new_key = false;
                }
                (None, Some(pin)) => {
                    if p.pq_pin() != Some(pin) {
                        return Ok((false, false));
                    }
                }
                (None, None) => {}
            }
        }
        let pq_key = (!p.pq_key.is_empty()).then_some(&p.pq_key);
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM first_profiles WHERE person = ?1", params![p.id])?;
        tx.execute(
            "INSERT INTO peers(id, name, profile_ts, profile_sig, avatar, status, status_text,
                               pq_key, profile_pq_sig)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                profile_ts = excluded.profile_ts,
                profile_sig = excluded.profile_sig,
                avatar = excluded.avatar,
                status = excluded.status,
                status_text = excluded.status_text,
                pq_key = excluded.pq_key,
                profile_pq_sig = excluded.profile_pq_sig",
            params![
                p.id,
                p.name,
                p.ts as i64,
                p.sig,
                p.avatar,
                p.status,
                p.status_text,
                pq_key,
                p.pq_sig
            ],
        )?;
        refresh_profile(&tx, &p.id)?;
        tx.commit()?;
        Ok((true, new_key))
    }

    /// Guarda el perfil que firma un equipo, si es el último suyo, es de verdad
    /// de esa persona y no está de baja. Devuelve de quién es, si se guardó.
    /// Lo barato se mira antes que las firmas.
    pub fn upsert_device_profile(&mut self, p: &DeviceProfile, now: u64) -> Result<Option<Id32>> {
        let Some(b) = p.body() else { return Ok(None) };
        let limit = now.saturating_add(PROFILE_AHEAD_MS);
        let last = limit.saturating_add(PROFILE_AHEAD_MS).min(i64::MAX as u64);
        if b.ts > last || is_revoked(&self.db, &b.person, &b.device)? {
            return Ok(None);
        }
        // La del primero la dice la declaración de su principal.
        let sql = if b.device == DeviceId::first_of(&b.person) {
            "SELECT p.pq_key FROM peers p JOIN accounts a ON a.person = p.id
             WHERE p.id = ?1 AND p.id = ?2 AND a.root IS NOT NULL AND p.pq_key IS NOT NULL"
        } else {
            "SELECT c.pq_key FROM certs c
             JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE c.person = ?1 AND c.device = ?2"
        };
        let keys: Vec<Vec<u8>> = self
            .db
            .prepare_cached(sql)?
            .query_map(params![b.person, b.device.0], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(pq_key) = keys.into_iter().find(|key| pq_pin(key) == b.pin) else {
            return Ok(None);
        };
        // Con la misma hora, el de contenido mayor: así da igual cuál llegue
        // antes.
        let known: Option<(i64, Vec<u8>)> = self
            .db
            .query_row(
                "SELECT ts, body FROM device_profiles WHERE person = ?1 AND device = ?2",
                params![b.person, b.device.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        // Uno mío de cuando tenía el reloj mal no impide poner otro.
        let known = known.filter(|known| known.0 <= last as i64);
        if known.is_some_and(|known| (b.ts as i64, &p.body) <= (known.0, &known.1))
            || !p.signed_by(&b.device, &pq_key)
        {
            return Ok(None);
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO device_profiles(
                 person, device, ts, ahead, name, avatar, status, status_text, body, sig, pq_sig)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                b.person,
                b.device.0,
                b.ts as i64,
                b.ts > limit,
                b.name,
                b.avatar,
                b.status,
                b.status_text,
                p.body,
                p.sig,
                p.pq_sig
            ],
        )?;
        refresh_profile(&tx, &b.person)?;
        tx.commit()?;
        Ok(Some(b.person))
    }

    /// Enseña los perfiles que estaban esperando a que llegara su hora.
    /// Devuelve de quiénes eran.
    pub fn show_due_profiles(&mut self, now: u64) -> Result<Vec<Id32>> {
        let limit = now.saturating_add(PROFILE_AHEAD_MS).min(i64::MAX as u64) as i64;
        let last = (limit as u64).saturating_add(PROFILE_AHEAD_MS).min(i64::MAX as u64) as i64;
        let people: Vec<Id32> = self
            .db
            .prepare_cached(&format!("SELECT DISTINCT person FROM device_profiles WHERE ahead != {AHEAD}"))?
            .query_map(params![limit, last], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if people.is_empty() {
            return Ok(people);
        }
        let tx = self.db.transaction()?;
        tx.execute(
            &format!("UPDATE device_profiles SET ahead = {AHEAD} WHERE ahead != {AHEAD}"),
            params![limit, last],
        )?;
        for person in &people {
            refresh_profile(&tx, person)?;
        }
        tx.commit()?;
        Ok(people)
    }

    /// Los `DeviceProfile` que tiene sentido enviar a `peer`: de las mismas
    /// personas que `profiles_for`, y solo de los equipos que valen.
    pub fn device_profiles_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<(Id32, DeviceProfile)>> {
        let mut q = self.db.prepare(&format!(
            "SELECT d.person, d.body, d.sig, d.pq_sig FROM device_profiles d
             WHERE {LIVE_PROFILE} AND (d.person = ?2 OR d.person IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1)))",
        ))?;
        let rows = q.query_map(params![peer, me], |r| {
            Ok((r.get(0)?, DeviceProfile { body: r.get(1)?, sig: r.get(2)?, pq_sig: r.get(3)? }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si mi perfil va ya en `DeviceProfile`: en cuanto mi cuenta tiene, o ha
    /// tenido, otro equipo.
    pub fn many_devices(&self, me: &Id32) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM certs c JOIN accounts a ON a.person = c.person AND a.root = c.root
                 WHERE c.person = ?1
                 UNION ALL SELECT 1 FROM device_profiles WHERE person = ?1",
            )?
            .exists(params![me])?)
    }

    /// La hora con la que `device` firma un cambio de mi perfil: posterior a
    /// todo lo que conozco, aunque mi reloj vaya atrasado, pero nunca con más
    /// adelanto del que los demás enseñan.
    pub fn next_profile_ts(&self, me: &Id32, device: &DeviceId, now: u64) -> Result<u64> {
        let limit = now.saturating_add(PROFILE_AHEAD_MS).min(i64::MAX as u64);
        let last: Option<i64> = self.db.query_row(
            "SELECT MAX(ts) FROM device_profiles WHERE person = ?1 AND ts <= ?2",
            params![me, limit as i64],
            |r| r.get(0),
        )?;
        let ts = last.map_or(now, |ts| now.max(ts as u64 + 1).min(limit));
        // El anterior mío lo firmé con el reloj mal puesto: si no es posterior
        // a él, no lo aceptará quien ya lo tenga. Uno más lejano no lo tiene
        // nadie.
        let last = limit.saturating_add(PROFILE_AHEAD_MS).min(i64::MAX as u64);
        let own: Option<i64> = self.db.query_row(
            "SELECT MAX(ts) FROM device_profiles WHERE person = ?1 AND device = ?2 AND ts <= ?3",
            params![me, device.0, last as i64],
            |r| r.get(0),
        )?;
        Ok(own.map_or(ts, |own| ts.max((own as u64).saturating_add(1))))
    }

    /// Lo que mi primer equipo firmó en `SignedProfile`, y su hora, si aún no
    /// ha firmado ningún `DeviceProfile` y ya le hace falta.
    pub fn unsigned_first(&self, me: &Id32) -> Result<Option<(OwnProfile, u64)>> {
        let signed = self
            .db
            .prepare_cached("SELECT 1 FROM device_profiles WHERE person = ?1 AND device = ?1")?
            .exists(params![me])?;
        if signed || !self.many_devices(me)? {
            return Ok(None);
        }
        first_profile(&self.db, me)
    }

    /// Lo que mi primer equipo tiene que firmar en `SignedProfile`, y con qué
    /// hora, para que las versiones publicadas vean lo mismo que las demás.
    /// Solo aceptan uno posterior al que ya tengan.
    pub fn mirror(&self, me: &Id32, now: u64) -> Result<Option<(OwnProfile, u64)>> {
        if !self.many_devices(me)? || is_revoked(&self.db, me, &DeviceId::first_of(me))? {
            return Ok(None);
        }
        let seen = self.own_profile(me)?;
        if seen.name.is_empty() {
            return Ok(None);
        }
        Ok(match first_profile(&self.db, me)? {
            Some((first, _)) if first == seen => None,
            Some((_, ts)) => Some((seen, now.max(ts.saturating_add(1)))),
            None => Some((seen, now)),
        })
    }

    /// Con qué perfil me quedo al dar de baja un equipo: el que se ve. Si no
    /// queda ninguno, el último que hubo; entonces es dudoso (`true`), porque
    /// lo firmó un equipo que ya no es mío, y hay que preguntar.
    pub fn kept_profile(&self, me: &Id32) -> Result<Option<(OwnProfile, bool)>> {
        let seen = self.own_profile(me)?;
        if !seen.name.is_empty() {
            return Ok(Some((seen, false)));
        }
        let last = self
            .db
            .query_row(
                "SELECT name, avatar, status, status_text FROM device_profiles
                 WHERE person = ?1 ORDER BY ahead = 2, ts DESC, device LIMIT 1",
                params![me],
                OwnProfile::read,
            )
            .optional()?;
        Ok(match last {
            Some(last) => Some((last, true)),
            None => first_profile(&self.db, me)?.map(|(first, _)| (first, true)),
        })
    }

    /// Mi perfil tal cual está guardado; el nombre está vacío si aún no se
    /// eligió.
    pub fn own_profile(&self, me: &Id32) -> Result<OwnProfile> {
        let row = self
            .db
            .query_row(
                "SELECT name, avatar, status, status_text FROM peers WHERE id = ?1",
                params![me],
                |r| {
                    Ok(OwnProfile {
                        name: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        avatar: r.get(1)?,
                        status: r.get(2)?,
                        status_text: r.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    // ── Imágenes ────────────────────────────────────────────────────────

    pub fn put_blob(&mut self, hash: &Id32, data: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO blobs(hash, data) VALUES(?1, ?2)",
            params![hash, data],
        )?;
        Ok(())
    }

    pub fn blob(&self, hash: &Id32) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT data FROM blobs WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Imágenes que algún perfil o servidor usa y que aún no tengo.
    pub fn missing_blobs(&self, me: &Id32) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare(&format!(
            "SELECT hash FROM ({REFERENCED_BLOBS}) WHERE hash NOT IN (SELECT hash FROM blobs)"
        ))?;
        let rows = q.query_map(params![me], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Borra las imágenes que ya nadie usa, por ejemplo la foto anterior de
    /// alguien que la cambió o la quitó. Devuelve cuántas borró.
    pub fn gc_blobs(&mut self, me: &Id32) -> Result<usize> {
        Ok(self.db.execute(
            &format!("DELETE FROM blobs WHERE hash NOT IN ({REFERENCED_BLOBS})"),
            params![me],
        )?)
    }

    /// Quién soy, si este equipo es el de esa clave. Lo apunta el propio
    /// equipo al unirse a una cuenta; nunca se deduce de lo que digan otros,
    /// que podrían certificar una copia de su clave.
    pub fn own_person(&self, device: &DeviceId) -> Result<Id32> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'own_person'", [], |r| r.get(0))
            .optional()?
            .unwrap_or(device.0))
    }

    #[cfg(test)]
    pub fn set_own_person(&self, person: &Id32) {
        self.db
            .execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('own_person', ?1)",
                params![person],
            )
            .unwrap();
    }

    /// Los equipos de una persona que conozco y no están dados de baja. El
    /// primero es el que tiene su misma clave, si lo hay y me fío de él.
    pub fn devices_of(&self, person: &Id32) -> Result<Vec<DeviceId>> {
        let mut out = Vec::new();
        if has_first(&self.db, person)? {
            out.push(DeviceId::first_of(person));
        }
        out.extend(self.certified(person)?);
        let mut live = Vec::with_capacity(out.len());
        for device in out {
            if !is_revoked(&self.db, person, &device)? && !live.contains(&device) {
                live.push(device);
            }
        }
        Ok(live)
    }

    /// Los equipos con certificado de una persona, estén o no de baja.
    fn certified(&self, person: &Id32) -> Result<Vec<DeviceId>> {
        let mut q = self.db.prepare_cached(
            "SELECT DISTINCT c.device FROM certs c
             JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE c.person = ?1 ORDER BY c.device",
        )?;
        let rows = q.query_map(params![person], |r| r.get(0).map(DeviceId))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si ese equipo puede hablar por esa persona: es el primero, o tiene un
    /// certificado suyo, y ella no lo ha dado de baja. Lo que digan de él
    /// otras personas no cuenta: cualquiera con una copia de su clave podría
    /// inutilizarlo para siempre.
    pub fn speaks_for(&self, device: &DeviceId, person: &Id32) -> Result<bool> {
        let theirs = if *device == DeviceId::first_of(person) {
            has_first(&self.db, person)?
        } else {
            certificate(&self.db, person, device)?
        };
        Ok(theirs && !is_revoked(&self.db, person, device)?)
    }

    // ── Cuentas ─────────────────────────────────────────────────────────

    /// Si esa persona dio de baja ese equipo suyo.
    pub fn is_revoked(&self, person: &Id32, device: &DeviceId) -> Result<bool> {
        is_revoked(&self.db, person, device)
    }

    /// Si esa persona ha dado de baja algún equipo.
    pub fn has_revoked(&self, person: &Id32) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM revoked r JOIN accounts a ON a.person = r.person AND a.root = r.root
                 WHERE r.person = ?1",
            )?
            .exists(params![person])?)
    }

    /// Clave ML-DSA-65 con la que se firma un evento: la del certificado de
    /// ese equipo o, si es el primero de su persona, la del perfil.
    pub fn event_pq_key(&self, ev: &Event) -> Result<Option<Vec<u8>>> {
        let Some(by) = &ev.by else {
            return self.pq_key(&ev.body.author.0);
        };
        Ok(self
            .db
            .prepare_cached(
                "SELECT c.pq_key FROM certs c
                 JOIN accounts a ON a.person = c.person AND a.root = c.root
                 WHERE c.person = ?1 AND c.author = ?2",
            )?
            .query_row(params![by.person, ev.body.author.0], |r| r.get(0))
            .optional()?)
    }

    /// La tarjeta de alguien, para un código: la huella de su principal y su
    /// firma. Una cuenta que se llama como su principal no la necesita.
    pub fn card(&self, person: &Id32) -> Result<Option<(Id32, Vec<u8>)>> {
        let Some((root, pq)) = root_of(&self.db, person)? else {
            return Ok(None);
        };
        let card: Vec<u8> = self.db.query_row(
            "SELECT card FROM roots WHERE person = ?1 AND root = ?2",
            params![person, root],
            |r| r.get(0),
        )?;
        Ok((!card.is_empty()).then(|| (root_pin(&root, &pq), card)))
    }

    /// Me dieron un código que no cuenta con el primer equipo de alguien. Si
    /// no lo conocía, no me fío de ese equipo hasta que otro suyo me lo
    /// aclare, aunque me haya llegado ya su principal: quien la da puede
    /// callarse la baja. Si lo conocía no cambia nada: un código no es una.
    pub fn beware_first(&mut self, person: &Id32, gone: Option<&Gone>, me: &Id32) -> Result<()> {
        if !related(&self.db, person, me)? {
            let gone = gone.map(|g| postcard::to_stdvec(g).expect("serializar prueba"));
            self.db.execute(
                "INSERT INTO accounts(person, wary, gone) VALUES(?1, 1, ?2)
                 ON CONFLICT(person) DO UPDATE SET wary = 1, gone = COALESCE(excluded.gone, gone)",
                params![person, gone],
            )?;
        }
        Ok(())
    }

    /// Otro equipo de esa persona me ha contado qué hay de baja: desde ahora,
    /// del primero vale lo que digan las declaraciones. Devuelve si antes no.
    /// Si el código demostraba que está de baja, sigue sin valer: quien no la
    /// menciona es que no la sabe.
    pub fn first_cleared(&mut self, person: &Id32) -> Result<bool> {
        let gone: Option<Vec<u8>> = self
            .db
            .query_row("SELECT gone FROM accounts WHERE person = ?1 AND wary", params![person], |r| r.get(0))
            .optional()?
            .flatten();
        if !is_revoked(&self.db, person, &DeviceId::first_of(person))?
            && let Some(gone) = gone.and_then(|g| postcard::from_bytes::<Gone>(&g).ok())
            && let Some((root, _)) = root_of(&self.db, person)?
            && gone.signed_by(person, &root)
        {
            return Ok(false);
        }
        let n = self
            .db
            .execute("UPDATE accounts SET wary = 0 WHERE person = ?1 AND wary", params![person])?;
        Ok(n > 0)
    }

    /// Si sigo sin fiarme del primer equipo de alguien por lo que decía su
    /// código.
    pub fn wary(&self, person: &Id32) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM accounts WHERE person = ?1 AND wary")?
            .exists(params![person])?)
    }

    /// La prueba de que el primer equipo de alguien está de baja, para un
    /// código.
    pub fn gone(&self, person: &Id32) -> Result<Option<Gone>> {
        let data: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT c.data FROM claims c JOIN accounts a ON a.person = c.person AND a.root = c.root
                 WHERE c.person = ?1 AND c.device = ?1 AND c.kind = 2 AND c.log IS NULL",
                params![person],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.and_then(|d| Gone::of(&postcard::from_bytes(&d).ok()?)))
    }

    /// Huella de la principal de alguien: la que conozco o la que vino en su
    /// código.
    pub fn root_pin(&self, person: &Id32) -> Result<Option<Id32>> {
        if let Some((root, pq)) = root_of(&self.db, person)? {
            return Ok(Some(root_pin(&root, &pq)));
        }
        Ok(self
            .db
            .query_row(
                "SELECT pin FROM accounts WHERE person = ?1",
                params![person],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Fija la huella que venía en un código. Devuelve `false` si no es la de
    /// la principal que ya conocía.
    pub fn set_root_pin(&mut self, person: &Id32, pin: &Id32) -> Result<bool> {
        if let Some(known) = self.root_pin(person)? {
            if known != *pin {
                set_conflict(&self.db, person)?;
            }
            return Ok(known == *pin);
        }
        self.db.execute(
            "INSERT INTO accounts(person, pin) VALUES(?1, ?2)
             ON CONFLICT(person) DO UPDATE SET pin = excluded.pin",
            params![person, pin],
        )?;
        Ok(true)
    }

    /// Alguien presentó otra principal para esa persona.
    #[cfg_attr(not(test), expect(dead_code, reason = "aún no hay pantalla que lo cuente"))]
    pub fn root_conflict(&self, person: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT conflict FROM accounts WHERE person = ?1",
                params![person],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Comprueba una declaración y, si vale, la guarda y la aplica.
    /// `via`: quién me la cuenta.
    pub fn learn_claim(&mut self, signed: &SignedClaim, me: &Id32, via: &Id32) -> Result<Learned> {
        self.take_claim(signed, me, Some(via))
    }

    /// Mi propia principal, recién salida de mis palabras. Es la única forma
    /// de tenerla: de la red no se acepta ninguna para mi cuenta.
    pub fn adopt_claim(&mut self, signed: &SignedClaim, me: &Id32) -> Result<Learned> {
        self.take_claim(signed, me, None)
    }

    fn take_claim(
        &mut self,
        signed: &SignedClaim,
        me: &Id32,
        via: Option<&Id32>,
    ) -> Result<Learned> {
        let Some(claim) = signed.claim() else {
            return Ok(Learned::Rejected);
        };
        let tx = self.db.transaction()?;
        let known = tx
            .prepare_cached("SELECT 1 FROM claims WHERE id = ?1")?
            .exists(params![signed.id()])?;
        if known {
            return Ok(Learned::Known);
        }
        let person = *claim.person();
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM claims WHERE person = ?1",
            params![person],
            |r| r.get(0),
        )?;
        if n as usize >= MAX_CLAIMS && !urgent(&tx, &claim)? {
            return Ok(Learned::Rejected);
        }
        let (mut gone, mut author, mut conflict) = (None, None, false);
        let (kind, about, log) = match &claim {
            Claim::Root {
                person_pq,
                root,
                root_pq,
                rendezvous,
                card,
                ..
            } => {
                let pin = root_pin(root, root_pq);
                let person_key = Keys { ed: &person, pq: person_pq };
                let signed = if person == *root {
                    // Se llama como su principal: no tiene primer equipo.
                    person_pq == root_pq && card.is_empty() && signed.signed_by(&[person_key])
                } else {
                    card_ok(&person, &pq_pin(person_pq), &pin, card)
                        && signed.signed_by(&[person_key, Keys { ed: root, pq: root_pq }])
                };
                if !signed {
                    return Ok(Learned::Rejected);
                }
                // La clave de la persona tiene que ser la de su perfil o la
                // de su código. Si no conozco ninguna vale esta, igual que
                // valdría la de su primer perfil.
                let peer: Option<(Option<Vec<u8>>, Option<Id32>)> = tx
                    .query_row(
                        "SELECT pq_key, pq_pin FROM peers WHERE id = ?1",
                        params![person],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let same = match peer {
                    Some((Some(key), _)) => key == *person_pq,
                    Some((None, Some(pin))) => pin == pq_pin(person_pq),
                    _ => true,
                };
                if !same {
                    return Ok(Learned::Rejected);
                }
                if person == *me && via.is_some() {
                    set_conflict(&tx, &person)?;
                    tx.commit()?;
                    return Ok(Learned::Conflict);
                }
                let pinned: Option<Id32> = tx
                    .query_row(
                        "SELECT pin FROM accounts WHERE person = ?1",
                        params![person],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                let roots: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM roots WHERE person = ?1",
                    params![person],
                    |r| r.get(0),
                )?;
                if roots as usize >= MAX_ROOTS && pinned != Some(pin) {
                    return Ok(Learned::Rejected);
                }
                ensure_peer(&tx, &person)?;
                tx.execute(
                    "UPDATE peers SET pq_key = ?2 WHERE id = ?1 AND pq_key IS NULL",
                    params![person, person_pq],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO roots(person, root, root_pq, rendezvous, card)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![person, root, root_pq, rendezvous, card],
                )?;
                // Vale la primera, o la del código si la había. Las demás se
                // guardan, por si un día hay que elegir otra.
                if root_of(&tx, &person)?.is_some() || pinned.is_some_and(|p| p != pin) {
                    set_conflict(&tx, &person)?;
                    conflict = true;
                } else {
                    tx.execute(
                        "INSERT INTO accounts(person, root) VALUES(?1, ?2)
                         ON CONFLICT(person) DO UPDATE SET root = excluded.root",
                        params![person, root],
                    )?;
                }
                (0, None, None)
            }
            Claim::Device {
                root,
                device,
                device_pq,
                ..
            } => {
                let Some(root_pq) = root_key(&tx, &person, root)? else {
                    return Ok(Learned::Waiting);
                };
                // Sin la firma del equipo, cualquiera podría decir que es suyo.
                let valid = device.0 != *root
                    && signed.signed_by(&[
                        Keys { ed: root, pq: &root_pq },
                        Keys { ed: &device.0, pq: device_pq },
                    ]);
                let Some(id) = author_of(&person, *device, device_pq).filter(|_| valid) else {
                    return Ok(Learned::Rejected);
                };
                // Certificar dos veces lo mismo no cambia nada.
                let again = tx
                    .prepare_cached("SELECT 1 FROM certs WHERE person = ?1 AND root = ?2 AND author = ?3")?
                    .exists(params![person, root, id.0])?;
                if again {
                    return Ok(Learned::Known);
                }
                let n: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM certs WHERE person = ?1 AND root = ?2",
                    params![person, root],
                    |r| r.get(0),
                )?;
                let new = (n as usize) < MAX_DEVICES
                    && tx.execute(
                        "INSERT OR IGNORE INTO certs(person, root, author, device, pq_key)
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![person, root, id.0, device.0, device_pq],
                    )? > 0;
                if !new {
                    return Ok(Learned::Rejected);
                }
                // Su dirección pudo llegar antes que su certificado.
                tx.execute(
                    "INSERT OR IGNORE INTO addrs(device, addr)
                     VALUES(?1, (SELECT addr FROM peers WHERE id = ?1))",
                    params![device.0],
                )?;
                author = Some(id);
                (1, Some(device.0), None)
            }
            Claim::Revoke { root, device, cut, .. } => {
                let Some(root_pq) = root_key(&tx, &person, root)? else {
                    return Ok(Learned::Waiting);
                };
                let log = cut.as_ref().map(|c| c.log);
                if let Some(refused) = spare_revoke(&tx, &person, root, device, cut.as_ref(), me)? {
                    return Ok(refused);
                }
                if !signed.signed_by(&[Keys { ed: root, pq: &root_pq }]) {
                    return Ok(Learned::Rejected);
                }
                // La que hubiera decía menos que esta.
                tx.execute(
                    "DELETE FROM claims WHERE person = ?1 AND kind = 2 AND root = ?2
                     AND device = ?3 AND log IS ?4",
                    params![person, root, device.0, log],
                )?;
                let new = tx.execute(
                    "INSERT OR IGNORE INTO revoked(person, root, device) VALUES(?1, ?2, ?3)",
                    params![person, root, device.0],
                )? > 0;
                if let Some(cut) = cut {
                    // Si dice dos cosas, vale la más estricta: así da igual
                    // en qué orden lleguen.
                    tx.execute(
                        "INSERT INTO cuts(person, root, device, log, seq, digest)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT(person, root, device, log) DO UPDATE SET
                             seq = excluded.seq, digest = excluded.digest
                         WHERE (excluded.seq, excluded.digest) < (seq, digest)",
                        params![
                            person,
                            root,
                            device.0,
                            cut.log,
                            cut.seq.min(i64::MAX as u64) as i64,
                            cut.digest
                        ],
                    )?;
                }
                if new && root_of(&tx, &person)?.is_some_and(|(r, _)| r == *root) {
                    device_gone(&tx, &person, &[*device], me)?;
                    gone = Some(*device);
                }
                (2, Some(device.0), log)
            }
        };
        tx.execute(
            "INSERT INTO claims(id, person, root, kind, device, log, data, via)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                signed.id(),
                person,
                claim.root(),
                kind,
                about,
                log,
                postcard::to_stdvec(signed).expect("serializar declaración"),
                via,
            ],
        )?;
        refresh_profile(&tx, &person)?;
        tx.commit()?;
        Ok(if conflict {
            Learned::Conflict
        } else {
            Learned::New { gone, author }
        })
    }

    /// Quien tenga la cuenta de una persona con dos principales decide cuál
    /// vale. Todo lo de las dos ya está guardado. Devuelve los equipos que con
    /// ella quedan de baja, cuyas conexiones hay que cortar.
    #[cfg_attr(not(test), expect(dead_code, reason = "aún no hay pantalla para elegir"))]
    pub fn choose_root(&mut self, person: &Id32, root: &Id32, me: &Id32) -> Result<Vec<DeviceId>> {
        let tx = self.db.transaction()?;
        let changed = root_key(&tx, person, root)?.is_some()
            && tx.execute(
                "UPDATE accounts SET root = ?2, conflict = 0 WHERE person = ?1 AND root IS NOT ?2",
                params![person, root],
            )? > 0;
        let gone: Vec<DeviceId> = if changed {
            let mut q = tx.prepare("SELECT device FROM revoked WHERE person = ?1 AND root = ?2")?;
            q.query_map(params![person, root], |r| r.get(0).map(DeviceId))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            Vec::new()
        };
        if !gone.is_empty() {
            device_gone(&tx, person, &gone, me)?;
        }
        if changed {
            refresh_profile(&tx, person)?;
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Alguien se presenta como otro equipo de una persona, con su principal y
    /// su certificado. Devuelve si lo es. Lo que enseña se guarda aunque no
    /// conozca a esa persona: sin ello no podría ni empezar a hablar. Antes
    /// se hace sitio, así que no puede haber más que conectados.
    pub fn introduce(
        &mut self,
        person: &Id32,
        root: &SignedClaim,
        device: &SignedClaim,
        conn: &DeviceId,
        me: &Id32,
        online: &HashSet<Id32>,
    ) -> Result<bool> {
        let (Some(Claim::Root { person: p1, root: r1, .. }), Some(Claim::Device { person: p2, root: r2, device: d, .. })) =
            (root.claim(), device.claim())
        else {
            return Ok(false);
        };
        if p1 != *person || p2 != *person || r1 != r2 || d != *conn {
            return Ok(false);
        }
        if !related(&self.db, person, me)? && self.strangers(me)?.1 >= STRANGER_CLAIMS {
            self.forget_strangers(person, me, online)?;
        }
        for claim in [root, device] {
            if !matches!(
                self.learn_claim(claim, me, person)?,
                Learned::New { .. } | Learned::Known
            ) {
                return Ok(false);
            }
        }
        // Puede ser de una principal que conozco pero no es la que vale.
        if root_of(&self.db, person)?.is_none_or(|(root, _)| root != r1) {
            return Ok(false);
        }
        self.speaks_for(conn, person)
    }

    /// Si esa persona tiene algo que ver conmigo.
    pub fn related(&self, person: &Id32, me: &Id32) -> Result<bool> {
        related(&self.db, person, me)
    }

    /// Si hay sitio para esa declaración, que me cuenta `from`. De quien no
    /// tiene nada que ver conmigo solo se admite lo suyo, y entre todos los
    /// desconocidos, hasta un tope. Para hacer sitio se olvida a los que no
    /// estén en `online`; lo que se pierda así se vuelve a pedir en cuanto
    /// tengamos algo que ver.
    pub fn claims_welcome(
        &mut self,
        claim: &Claim,
        from: &Id32,
        me: &Id32,
        online: &HashSet<Id32>,
    ) -> Result<bool> {
        let person = claim.person();
        if from == me || urgent(&self.db, claim)? {
            return Ok(true);
        }
        let count = |sql: &str, id: &Id32| -> Result<usize> {
            let n: i64 = self.db.prepare_cached(sql)?.query_row(params![id], |r| r.get(0))?;
            Ok(n as usize)
        };
        // Lo que quepa de alguien que me importa no depende de cuánto me haya
        // contado ya quien me lo dice.
        // Las bajas se cuentan aparte de lo demás, y los cortes no gastan
        // sitio de nadie: los que hacen falta los deja pasar `urgent`.
        let same = match claim {
            Claim::Revoke { cut: Some(_), .. } => None,
            Claim::Revoke { .. } => {
                Some("SELECT COUNT(*) FROM claims WHERE person = ?1 AND kind = 2 AND log IS NULL")
            }
            _ => Some("SELECT COUNT(*) FROM claims WHERE person = ?1 AND kind < 2"),
        };
        if let Some(same) = same
            && related(&self.db, person, me)?
            && count(same, person)? < PERSON_CLAIMS
        {
            return Ok(true);
        }
        if count("SELECT COUNT(*) FROM claims WHERE via = ?1", from)? >= SENDER_CLAIMS {
            return Ok(false);
        }
        // Al entrar en un servidor, sus miembros aún son desconocidos.
        if related(&self.db, person, me)? || !self.pending_joins_for(from, true)?.is_empty() {
            return Ok(true);
        }
        if from != person
            || count("SELECT COUNT(*) FROM claims WHERE person = ?1", person)? >= STRANGER_EACH
        {
            return Ok(false);
        }
        if self.strangers(me)?.1 < STRANGER_CLAIMS {
            return Ok(true);
        }
        self.forget_strangers(person, me, online)?;
        Ok(self.strangers(me)?.1 < STRANGER_CLAIMS)
    }

    /// Personas con declaraciones guardadas y sin relación conmigo, y
    /// cuántas suman.
    fn strangers(&self, me: &Id32) -> Result<(Vec<Id32>, usize)> {
        let mut q = self
            .db
            .prepare_cached("SELECT person, COUNT(*) FROM claims GROUP BY person")?;
        let rows = q.query_map([], |r| Ok((r.get::<_, Id32>(0)?, r.get::<_, i64>(1)? as usize)))?;
        let (mut who, mut total) = (Vec::new(), 0);
        for row in rows {
            let (person, n) = row?;
            if !related(&self.db, &person, me)? {
                who.push(person);
                total += n;
            }
        }
        Ok((who, total))
    }

    /// Si vuelvo a tratar con ellos, me lo contarán otra vez.
    fn forget_strangers(
        &mut self,
        except: &Id32,
        me: &Id32,
        online: &HashSet<Id32>,
    ) -> Result<()> {
        let (who, _) = self.strangers(me)?;
        let tx = self.db.transaction()?;
        for person in who.iter().filter(|p| *p != except && !online.contains(*p)) {
            for table in
                ["claims", "accounts", "roots", "certs", "revoked", "cuts", "hints", "device_profiles"]
            {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE person = ?1"),
                    params![person],
                )?;
            }
            refresh_profile(&tx, person)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// El corte que deja como está lo que tengo de un equipo en un registro.
    #[cfg_attr(not(test), expect(dead_code, reason = "se usa al quitar equipos"))]
    pub fn cut_here(&self, log: &Id32, author: &AuthorId) -> Result<ClaimCut> {
        let ids = author_ids(&self.db, log, author)?;
        Ok(ClaimCut {
            log: *log,
            seq: ids.len() as u64,
            digest: run_digest(&ids),
        })
    }

    /// `ids`: los eventos que me faltan de un equipo dado de baja, seguidos y
    /// hasta su corte, tal como los da alguien; `ev` es uno de ellos. Si con
    /// los que ya tengo cuadran con la huella, desde ahora se admiten.
    pub fn vouch(&mut self, ev: &Event, ids: &[Id32]) -> Result<bool> {
        let log = &ev.body.log;
        let tx = self.db.transaction()?;
        let cut: Option<(i64, Id32)> = tx
            .query_row(
                "SELECT c.seq, c.digest FROM cuts c
                 JOIN accounts a ON a.person = c.person AND a.root = c.root
                 WHERE c.person = ?1 AND c.device = ?2 AND c.log = ?3",
                params![ev.person(), ev.device().0, log],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut all = author_ids(&tx, log, &ev.body.author)?;
        all.extend(ids);
        if cut != Some((all.len() as i64, run_digest(&all))) {
            return Ok(false);
        }
        for id in ids {
            tx.execute("INSERT OR IGNORE INTO vouched(id) VALUES(?1)", params![id])?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Como si hubiera hecho falta su sitio.
    #[cfg(test)]
    pub fn forget(&mut self, person: &Id32) {
        for table in ["claims", "accounts", "roots", "certs", "revoked", "cuts", "hints", "device_profiles"] {
            let sql = format!("DELETE FROM {table} WHERE person = ?1");
            self.db.execute(&sql, params![person]).unwrap();
        }
    }

    #[cfg(test)]
    pub fn vouched_count(&self) -> i64 {
        self.db.query_row("SELECT COUNT(*) FROM vouched", [], |r| r.get(0)).unwrap()
    }


    /// Las personas de las que puedo contarle algo a `peer`: yo, él y quienes
    /// comparten algo con él. A otro equipo mío, todas las que conozco.
    pub fn people_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<Id32>> {
        let sql = if peer == me {
            "SELECT ?1 UNION SELECT ?2 UNION SELECT person FROM accounts UNION SELECT member FROM members"
        } else {
            "SELECT ?1 UNION SELECT ?2 UNION SELECT member FROM members WHERE log IN (
                 SELECT log FROM members WHERE member = ?1)"
        };
        let mut people: Vec<Id32> = self
            .db
            .prepare_cached(sql)?
            .query_map(params![peer, me], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Primero lo nuestro.
        people.sort_by_key(|p| p != me && p != peer);
        Ok(people)
    }

    /// Declaraciones que tiene sentido enviar a `peer`, de las personas de
    /// `people_for`.
    pub fn claims_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<SignedClaim>> {
        self.claims_about(&self.people_for(peer, me)?, peer, me)
    }

    /// Las de unas personas, una detrás de otra y en el orden en que se
    /// entienden: principal, certificados y bajas. Así la baja llega cuando ya
    /// se sabe que el equipo es suyo, y ningún tope la deja fuera (`urgent`).
    /// Los certificados de los que están de baja van delante de los demás.
    /// De quien tiene varias principales, solo lo de la que vale.
    pub fn claims_about(&self, people: &[Id32], peer: &Id32, me: &Id32) -> Result<Vec<SignedClaim>> {
        let mut q = self.db.prepare_cached(
            "SELECT c.data FROM claims c
             JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE c.person = ?3
             AND (?1 = ?2 OR c.log IS NULL
                  OR c.log IN (SELECT log FROM members WHERE member = ?1)
                  OR c.log IN (SELECT id FROM logs WHERE kind = 0 AND peer = ?1))
             ORDER BY c.kind, (c.kind = 1 AND NOT EXISTS (SELECT 1 FROM revoked r
                 WHERE r.person = c.person AND r.root = c.root AND r.device = c.device)),
                 c.log IS NOT NULL, c.id",
        )?;
        let mut out = Vec::new();
        for person in people {
            let rows = q.query_map(params![peer, me, person], |r| r.get::<_, Vec<u8>>(0))?;
            for data in rows {
                out.extend(postcard::from_bytes::<SignedClaim>(&data?).ok());
            }
        }
        Ok(out)
    }

    /// Guarda cómo llegar a un equipo. La del primero de cada persona está
    /// donde siempre, en `peers`.
    pub fn set_addr(&mut self, device: &DeviceId, addr: &[u8], overwrite: bool) -> Result<()> {
        let keep = if overwrite { "" } else { " AND addr IS NULL" };
        let certified = self
            .db
            .prepare_cached("SELECT 1 FROM addrs WHERE device = ?1")?
            .exists(params![device.0])?;
        let (table, key) = if certified {
            ("addrs", "device")
        } else {
            ensure_peer(&self.db, &device.0)?;
            ("peers", "id")
        };
        self.db.execute(
            &format!("UPDATE {table} SET addr = ?2 WHERE {key} = ?1{keep}"),
            params![device.0, addr],
        )?;
        Ok(())
    }

    pub fn addr(&self, device: &DeviceId) -> Result<Option<Vec<u8>>> {
        let addr: Option<Option<Vec<u8>>> = self
            .db
            .query_row(
                "SELECT addr FROM addrs WHERE device = ?1 AND addr IS NOT NULL
                 UNION ALL SELECT addr FROM peers WHERE id = ?1",
                params![device.0],
                |r| r.get(0),
            )
            .optional()?;
        Ok(addr.flatten())
    }

    /// Los sitios donde llamar a una persona, según un código suyo. Sustituyen
    /// a los de un código anterior, y no a lo que ya sé de sus equipos.
    pub fn set_hints(&mut self, person: &Id32, addrs: &[(DeviceId, Vec<u8>)]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM hints WHERE person = ?1", params![person])?;
        for (device, addr) in addrs {
            tx.execute(
                "INSERT OR REPLACE INTO hints(person, device, addr) VALUES(?1, ?2, ?3)",
                params![person, device.0, addr],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Lo que decía un código de cómo llegar a ese equipo.
    pub fn hint(&self, person: &Id32, device: &DeviceId) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT addr FROM hints WHERE person = ?1 AND device = ?2",
                params![person, device.0],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Quien contestó ahí no era esa persona.
    pub fn drop_hint(&mut self, person: &Id32, device: &DeviceId) -> Result<()> {
        self.db.execute(
            "DELETE FROM hints WHERE person = ?1 AND device = ?2",
            params![person, device.0],
        )?;
        Ok(())
    }

    /// Perfiles que tiene sentido enviar a `peer`: el mío y los de quienes
    /// comparten servidor con él.
    pub fn profiles_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<SignedProfile>> {
        let mut q = self.db.prepare(
            "SELECT id, iif(f.person IS NULL, p.name, f.name), profile_ts, profile_sig,
                    iif(f.person IS NULL, p.avatar, f.avatar),
                    iif(f.person IS NULL, p.status, f.status),
                    iif(f.person IS NULL, p.status_text, f.status_text),
                    pq_key, profile_pq_sig
             FROM peers p LEFT JOIN first_profiles f ON f.person = p.id
             WHERE profile_sig IS NOT NULL AND (id = ?2 OR id IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1)))",
        )?;
        let rows = q.query_map(params![peer, me], |r| {
            Ok(SignedProfile {
                id: r.get(0)?,
                name: r.get(1)?,
                ts: r.get::<_, i64>(2)? as u64,
                sig: r.get(3)?,
                avatar: r.get(4)?,
                status: r.get(5)?,
                status_text: r.get(6)?,
                pq_key: r.get::<_, Option<Vec<u8>>>(7)?.unwrap_or_default(),
                pq_sig: r.get::<_, Option<Vec<u8>>>(8)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Direcciones conocidas de quienes comparten servidor con `peer`.
    pub fn addrs_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<Vec<u8>>> {
        let mut q = self.db.prepare(
            "SELECT addr FROM peers
             WHERE addr IS NOT NULL AND id != ?1 AND id != ?2 AND id IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1))
             UNION SELECT d.addr FROM addrs d
             JOIN certs c ON c.device = d.device
             JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE d.addr IS NOT NULL AND c.person != ?1 AND c.person != ?2 AND c.person IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1))",
        )?;
        let rows = q.query_map(params![peer, me], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Todos los equipos con los que conviene mantener conexión, y de quién
    /// espero que sean: los de la gente que conozco y los de aquella a la que
    /// le pedí entrar en un servidor.
    pub fn known_peers(&self, me: &Id32) -> Result<Vec<(Id32, DeviceId)>> {
        let mut q = self.db.prepare(
            "SELECT peer FROM logs WHERE kind = 0 UNION SELECT member FROM members
             UNION SELECT inviter FROM pending_joins",
        )?;
        let people: Vec<Id32> = q
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut q = self.db.prepare("SELECT device FROM hints WHERE person = ?1")?;
        let mut out = Vec::new();
        for person in people.iter().filter(|p| *p != me) {
            let mut devices = self.devices_of(person)?;
            for device in q.query_map(params![person], |r| r.get(0).map(DeviceId))? {
                let device = device?;
                if !devices.contains(&device) && !self.is_revoked(person, &device)? {
                    devices.push(device);
                }
            }
            out.extend(devices.into_iter().map(|d| (*person, d)));
        }
        Ok(out)
    }

    // ── Registros ───────────────────────────────────────────────────────

    pub fn log_info(&self, log: &Id32) -> Result<Option<LogInfo>> {
        log_info(&self.db, log)
    }

    /// Crea (si hace falta) la conversación directa con `peer`.
    pub fn ensure_dm(&mut self, me: &Id32, peer: &Id32, now: u64) -> Result<Id32> {
        let log = dm_log_id(me, peer);
        create_dm(&self.db, &log, peer, now)?;
        Ok(log)
    }

    pub fn is_member(&self, log: &Id32, id: &Id32) -> Result<bool> {
        is_member(&self.db, log, id)
    }

    /// Registros que `peer` tiene derecho a recibir de mí.
    pub fn shared_logs(&self, peer: &Id32) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare(
            "SELECT id FROM logs WHERE kind = 0 AND peer = ?1
             UNION SELECT log FROM members WHERE member = ?1",
        )?;
        let rows = q.query_map(params![peer], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A quién hay que difundir los eventos de un registro.
    pub fn recipients(&self, log: &Id32, me: &Id32) -> Result<Vec<Id32>> {
        let Some(info) = self.log_info(log)? else {
            return Ok(Vec::new());
        };
        if !info.is_server {
            return Ok(info.peer.into_iter().collect());
        }
        let mut q = self
            .db
            .prepare("SELECT member FROM members WHERE log = ?1 AND member != ?2")?;
        let rows = q.query_map(params![log, me], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clock(&self, log: &Id32) -> Result<LogClock> {
        let mut q = self
            .db
            .prepare("SELECT author, MAX(seq) FROM events WHERE log = ?1 GROUP BY author")?;
        let rows = q.query_map(params![log], |r| {
            Ok((AuthorId(r.get(0)?), r.get::<_, i64>(1)? as u64))
        })?;
        Ok(LogClock {
            log: *log,
            clock: rows.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// Eventos del registro que le faltan a quien tiene el reloj `theirs`,
    /// en el orden en que los guardé yo. Ese orden garantiza que cada evento
    /// llega después de aquello de lo que depende.
    pub fn events_after(&self, log: &Id32, theirs: &[(AuthorId, u64)]) -> Result<Vec<SignedEvent>> {
        let theirs: HashMap<&AuthorId, u64> = theirs.iter().map(|(a, s)| (a, *s)).collect();
        let mut q = self.db.prepare(
            // Sin firma post-cuántica solo quedan eventos antiguos de
            // otros; nadie los aceptaría, así que no se reenvían.
            "SELECT author, seq, body, sig, pq_sig FROM events
                 WHERE log = ?1 AND pq_sig IS NOT NULL ORDER BY n",
        )?;
        let mut rows = q.query(params![log])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let author = AuthorId(r.get(0)?);
            let seq = r.get::<_, i64>(1)? as u64;
            if seq > theirs.get(&author).copied().unwrap_or(0) {
                out.push(SignedEvent {
                    body: r.get(2)?,
                    sig: r.get(3)?,
                    pq_sig: r.get(4)?,
                });
            }
        }
        Ok(out)
    }

    /// Indica si `theirs` contiene eventos que yo no tengo.
    /// Este equipo ya tiene todo lo que otro le dijo tener de ese servidor:
    /// desde aquí puede dar órdenes en él.
    pub fn mark_caught_up(&self, log: &Id32) -> Result<()> {
        mark_caught_up(&self.db, log)
    }

    /// Si este equipo ya se puso al día con ese servidor alguna vez.
    pub fn is_caught_up(&self, log: &Id32) -> Result<bool> {
        caught_up(&self.db, log)
    }

    // ── Borrar y ceder con las palabras (apartado 6) ────────────────────

    /// Mi declaración `Root`, tal como se guarda, si es la que vale.
    pub fn root_claim(&self, person: &Id32) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT c.data FROM claims c JOIN accounts a ON a.person = c.person AND a.root = c.root
                 WHERE c.person = ?1 AND c.kind = 0 LIMIT 1",
                params![person],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Mis servidores, de los que estoy al día, donde aún no he escrito mi
    /// `OwnerRoot`. Solo los escribe el primer equipo, en los que creó él.
    pub fn owner_roots_due(&self, device: &DeviceId) -> Result<Vec<Id32>> {
        let me = self.own_person(device)?;
        if device.0 != me || self.root_claim(&me)?.is_none() {
            return Ok(Vec::new());
        }
        let servers: Vec<Id32> = {
            let mut q = self.db.prepare(
                "SELECT id FROM logs WHERE kind = ?1 AND owner = ?2 AND gone = 0 AND deleted = 0",
            )?;
            q.query_map(params![KIND_SERVER, me], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for log in servers {
            if !caught_up(&self.db, &log)? {
                continue;
            }
            let orders = load_orders(&self.db, &log)?;
            let mine = orders.iter().any(|o| o.person == me && matches!(o.payload, Payload::OwnerRoot { .. }));
            let created = orders.iter().any(|o| {
                o.person == me && o.seq == 1 && o.author == AuthorId::first_of(&me)
                    && matches!(o.payload, Payload::ServerCreate { .. })
            });
            if created && !mine {
                out.push(log);
            }
        }
        Ok(out)
    }

    /// Si ya escribí mi `OwnerRoot` en ese servidor: desde ahí borrarlo pide
    /// las palabras.
    pub fn has_owner_root(&self, log: &Id32, person: &Id32) -> Result<bool> {
        Ok(load_orders(&self.db, log)?
            .iter()
            .any(|o| &o.person == person && matches!(o.payload, Payload::OwnerRoot { .. })))
    }

    /// El dueño de ahora: `(turno, equipo con la pluma, huella anterior)`.
    pub fn owner_turn(&self, log: &Id32) -> Result<Option<(u32, AuthorId, Id32)>> {
        let st = orders::compute(log, load_orders(&self.db, log)?);
        Ok(st.turns.last().map(|t| ((st.turns.len() - 1) as u32, t.pen, t.prev)))
    }

    /// La última propuesta del dueño de ahora, a quién y su identificador.
    pub fn owner_offer(&self, log: &Id32) -> Result<Option<(Id32, Id32)>> {
        let st = orders::compute(log, load_orders(&self.db, log)?);
        let orders = load_orders(&self.db, log)?;
        let last = orders
            .iter()
            .filter(|o| o.person == st.owner && st.owner_at(&o.person, &o.author, o.seq))
            .filter_map(|o| match &o.payload {
                Payload::OwnerOffer { to } => Some((o.mts, o.author, o.seq, o.id, *to)),
                _ => None,
            })
            .max_by_key(|(mts, author, seq, ..)| (*mts, *author, *seq));
        Ok(last.and_then(|(.., id, to)| to.map(|to| (id, to))))
    }

    /// La respuesta con que `person` aceptó esa propuesta, si no se retiró
    /// después.
    pub fn owner_answer(&self, log: &Id32, offer: &Id32, person: &Id32) -> Result<Option<Id32>> {
        let orders = load_orders(&self.db, log)?;
        let last = orders
            .iter()
            .filter(|o| &o.person == person)
            .filter_map(|o| match &o.payload {
                Payload::OwnerAnswer { offer: x, claim } if x == offer => Some((o.mts, o.author, o.seq, o.id, claim.is_some())),
                _ => None,
            })
            .max_by_key(|(mts, author, seq, ..)| (*mts, *author, *seq));
        Ok(last.filter(|x| x.4).map(|x| x.3))
    }

    /// Hasta dónde llega cada equipo de una persona en un registro, con la
    /// huella de su cadena.
    pub fn last_of(&self, log: &Id32, person: &Id32) -> Result<Vec<(AuthorId, u64, Id32)>> {
        let rows: Vec<(AuthorId, u64)> = {
            let mut q = self.db.prepare(
                "SELECT e.author, MAX(e.seq) FROM events e LEFT JOIN authors a ON a.author = e.author
                 WHERE e.log = ?1 AND COALESCE(a.person, e.author) = ?2 GROUP BY e.author",
            )?;
            q.query_map(params![log, person], |r| Ok((AuthorId(r.get(0)?), r.get::<_, i64>(1)? as u64)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for (author, seq) in rows {
            if let Some(chain) = chain_at(&self.db, log, &author, seq)? {
                out.push((author, seq, chain));
            }
        }
        Ok(out)
    }

    /// Los servidores escondidos por un borrado sin palabras hace más de 30
    /// días se borran de verdad.
    pub fn purge_hidden(&mut self, now: u64) -> Result<usize> {
        const KEEP_MS: u64 = 30 * 24 * 3600 * 1000;
        let logs: Vec<Id32> = {
            let mut q = self.db.prepare("SELECT id FROM logs WHERE hidden != 0 AND deleted = 0 AND hidden < ?1")?;
            q.query_map(params![now.saturating_sub(KEEP_MS).min(i64::MAX as u64) as i64], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let tx = self.db.transaction()?;
        for log in &logs {
            delete_server(&tx, log)?;
        }
        tx.commit()?;
        Ok(logs.len())
    }

    /// Fija, con lo que conozco, lo que deja a alguien fuera de un servidor
    /// mío por una orden sin lista, con un sello que no saca a nadie
    /// (`stale_payloads`). Una vez por persona: lo nuevo ya lleva lista. La
    /// lista solo conoce de esa persona lo de antes de la orden vieja
    /// (`sealed_upto`): lo que escribió después no pasa a contar.
    ///
    /// Sirve desde cualquier equipo del dueño que esté al día; el nodo lo
    /// repite al ponerse al día (`stale_to_resign`). Si falla un servidor,
    /// se apunta y se sigue con los demás.
    pub fn resign_stale(&mut self, sk: &SecretKey, pq: &PqSigner, now: u64) -> Result<usize> {
        let device = DeviceId(*sk.public().as_bytes());
        let me = self.own_person(&device)?;
        let servers: Vec<Id32> = {
            let mut q = self.db.prepare(
                "SELECT id FROM logs WHERE kind = ?1 AND owner = ?2 AND gone = 0 AND deleted = 0",
            )?;
            q.query_map(params![KIND_SERVER, me], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut done = 0;
        for log in servers {
            match self.resign_stale_in(sk, pq, log, now) {
                Ok(n) => done += n,
                Err(e) => warn!("no se pudieron volver a firmar las expulsiones de {}: {e}", hex(&log)),
            }
        }
        Ok(done)
    }

    /// Las expulsiones y vetos sin lista que tendría que volver a firmar,
    /// por servidor mío con el que estoy al día. Es lo que hace
    /// `resign_stale` al arrancar, para el nodo al ponerse al día: así no
    /// espera a la siguiente recarga ni al primer equipo del dueño.
    pub fn stale_to_resign(&self, me: &Id32) -> Result<Vec<(Id32, Payload)>> {
        let servers: Vec<Id32> = {
            let mut q = self.db.prepare_cached(
                "SELECT id FROM logs WHERE kind = ?1 AND owner = ?2 AND gone = 0 AND deleted = 0",
            )?;
            q.query_map(params![KIND_SERVER, me], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for log in servers {
            if !caught_up(&self.db, &log)? {
                continue;
            }
            let st = orders::compute(&log, load_orders(&self.db, &log)?);
            out.extend(stale_payloads(st).into_iter().map(|p| (log, p)));
        }
        Ok(out)
    }

    /// `resign_stale` en un servidor: cuántas volvió a firmar.
    fn resign_stale_in(&mut self, sk: &SecretKey, pq: &PqSigner, log: Id32, now: u64) -> Result<usize> {
        if !caught_up(&self.db, &log)? {
            return Ok(0);
        }
        let mut done = 0;
        // De cada persona sale una cada vez: al fijarla puede salir otra.
        for _ in 0..SEAL_ROUNDS {
            let payloads = stale_payloads(orders::compute(&log, load_orders(&self.db, &log)?));
            if payloads.is_empty() {
                break;
            }
            for payload in payloads {
                self.append(sk, pq, log, payload, now)?;
                done += 1;
            }
        }
        Ok(done)
    }

    pub fn is_behind(&self, log: &Id32, theirs: &[(AuthorId, u64)]) -> Result<bool> {
        let mine: HashMap<AuthorId, u64> = self.clock(log)?.clock.into_iter().collect();
        Ok(theirs
            .iter()
            .any(|(a, s)| *s > mine.get(a).copied().unwrap_or(0)))
    }

    // ── Borradores ──────────────────────────────────────────────────────

    /// Todo lo que tengo a medio escribir.
    pub fn drafts(&self) -> Result<Vec<DraftView>> {
        let some_hex = |raw: Vec<u8>| (!raw.is_empty()).then(|| hex(&raw));
        // Los de un sitio que ya no está no se enseñan, pero se guardan: si
        // lo que lo quitó era provisional, vuelven con él.
        let mut q = self.db.prepare(
            "SELECT d.log, d.channel, d.thread, d.kind, d.text, d.caret, d.reply_to FROM drafts d
             WHERE NOT EXISTS(SELECT 1 FROM logs l WHERE l.id = d.log AND l.gone != 0)
               AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(d.log))
               AND (length(d.channel) = 0
                    OR NOT EXISTS(SELECT 1 FROM logs l WHERE l.id = d.log AND l.kind = ?1)
                    OR EXISTS(SELECT 1 FROM channels c WHERE c.log = d.log AND c.id = d.channel AND c.deleted = 0))
               AND (length(d.thread) = 0
                    OR EXISTS(SELECT 1 FROM messages m WHERE m.id = d.thread AND m.log = d.log)
                    OR EXISTS(SELECT 1 FROM tasks t WHERE t.id = d.thread AND t.log = d.log)
                    OR EXISTS(SELECT 1 FROM wiki w WHERE w.id = d.thread AND w.log = d.log))
             ORDER BY d.rowid",
        )?;
        let rows = q.query_map(params![KIND_SERVER], |r| {
            let kind: String = r.get(3)?;
            Ok(DraftView {
                chat: some_hex(r.get(0)?),
                channel: some_hex(r.get(1)?),
                thread: some_hex(r.get(2)?),
                kind: (!kind.is_empty()).then_some(kind),
                text: r.get(4)?,
                caret: r.get(5)?,
                reply_to: r.get::<_, Option<Id32>>(6)?.map(|id| hex(&id)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Guarda lo que hay escrito en un sitio en lugar de lo anterior; sin
    /// texto, lo borra. Si el sitio ya se eliminó no se guarda nada: lo
    /// último que se tecleó puede llegar justo después, y nadie lo quitaría.
    pub fn set_draft(
        &mut self,
        place: &DraftPlace,
        text: &str,
        caret: u32,
        reply_to: Option<&Id32>,
    ) -> Result<()> {
        let log = place.log.as_ref().map_or(&[][..], |id| id);
        let channel = place.channel.as_ref().map_or(&[][..], |id| id);
        let thread = place.thread.as_ref().map_or(&[][..], |id| id);
        let kind = place.kind.unwrap_or_default();
        let tx = self.db.transaction()?;
        if text.is_empty() || draft_place_gone(&tx, place)? {
            tx.execute(
                "DELETE FROM drafts WHERE log = ?1 AND channel = ?2 AND thread = ?3 AND kind = ?4",
                params![log, channel, thread, kind],
            )?;
        } else {
            tx.execute(
                "INSERT INTO drafts(log, channel, thread, kind, text, caret, reply_to)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(log, channel, thread, kind) DO UPDATE
                 SET text = excluded.text, caret = excluded.caret, reply_to = excluded.reply_to",
                params![log, channel, thread, kind, text, caret, reply_to],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ── Eventos ─────────────────────────────────────────────────────────

    /// Crea, firma y guarda un evento propio al final de mi secuencia. El
    /// contenido de mensajería se cifra con la clave de mi época actual.
    pub fn append(
        &mut self,
        sk: &SecretKey,
        pq: &PqSigner,
        log: Id32,
        payload: Payload,
        now: u64,
    ) -> Result<(Event, Applied)> {
        let device = DeviceId(*sk.public().as_bytes());
        let me = self.own_person(&device)?;
        let by = By::new(&me, device, pq.public());
        let author = by.map_or(AuthorId::first_of(&me), |by| by.author());
        let seq = max_seq(&self.db, &log, &author)? + 1;
        let mut new_epoch = None;
        let ts = if payload.is_content() {
            content::sign_ts(&self.db, &log, &payload, &me, now)?
        } else {
            now
        };
        let payload = if payload.is_content() {
            let (key, new) = self.current_epoch(&log, now)?;
            new_epoch = new.then_some(key);
            seal_payload(&key, &log, &author, seq, &payload)
        } else {
            payload
        };
        let is_server = log_info(&self.db, &log)?.is_some_and(|i| i.is_server)
            || matches!(payload, Payload::ServerCreate { .. });
        // Desde fuera no se escribe: se guardaría sin contar.
        if is_server && !is_order(&payload) && !is_member(&self.db, &log, &me)? {
            return Err(Error::Forbidden);
        }
        // Sin haberse puesto al día, una orden no conocería lo de los demás:
        // un cese desde un equipo recién añadido anularía todo lo del cesado.
        // Salir vale siempre.
        if is_server
            && is_order(&payload)
            && !matches!(payload, Payload::ServerCreate { .. } | Payload::MemberLeave)
            && !caught_up(&self.db, &log)?
        {
            return Err(Error::Invalid("este equipo aún no se ha puesto al día con el servidor"));
        }
        let known = if is_server && is_order(&payload) {
            Some(build_known(&self.db, &log, &author, &payload)?)
        } else {
            None
        };
        let event = Event::create_with(
            sk,
            pq,
            by,
            EventBody {
                log,
                author,
                seq,
                ts,
                payload,
            },
            known.as_ref(),
        );
        // Lo mío vale ya, aunque haya una tanda abierta.
        match self.ingest_now(&event, &me, now, false)? {
            Ingest::Applied(mut a) => {
                a.new_epoch = new_epoch;
                Ok((event, a))
            }
            _ => Err(Error::Forbidden),
        }
    }

    // ── Épocas de cifrado ───────────────────────────────────────────────

    /// Clave con la que cifro ahora en `log`, y si la acabo de crear. Se
    /// renueva cada cierto tiempo o número de usos.
    fn current_epoch(&mut self, log: &Id32, now: u64) -> Result<(Key, bool)> {
        let current: Option<(EpochId, Key, i64, i64)> = self
            .db
            .query_row(
                "SELECT id, key, created, uses FROM epochs
                 WHERE log = ?1 AND mine = 1 ORDER BY created DESC LIMIT 1",
                params![log],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, key, created, uses)) = current
            && now.saturating_sub(created as u64) < EPOCH_MAX_AGE_MS
            && uses < EPOCH_MAX_USES
        {
            self.db.execute(
                "UPDATE epochs SET uses = uses + 1 WHERE log = ?1 AND id = ?2",
                params![log, id],
            )?;
            return Ok((key, false));
        }
        let key: Key = crypto::random();
        self.db.execute(
            "INSERT INTO epochs(log, id, key, created, mine, uses) VALUES(?1, ?2, ?3, ?4, 1, 1)",
            params![log, epoch_id(&key), key, now as i64],
        )?;
        Ok((key, true))
    }

    /// Guarda una clave recibida de otro miembro. Devuelve si era nueva.
    pub fn add_epoch(&mut self, log: &Id32, key: &Key, now: u64) -> Result<bool> {
        Ok(self.db.execute(
            "INSERT OR IGNORE INTO epochs(log, id, key, created) VALUES(?1, ?2, ?3, ?4)",
            params![log, epoch_id(key), key, now as i64],
        )? > 0)
    }

    /// De las épocas pedidas, las claves que tengo.
    pub fn epoch_keys(&self, log: &Id32, epochs: &[EpochId]) -> Result<Vec<Key>> {
        let mut out = Vec::new();
        for epoch in epochs {
            if let Some(key) = epoch_key(&self.db, log, epoch)? {
                out.push(key);
            }
        }
        Ok(out)
    }

    /// Épocas de `log` cuya clave me falta para leer eventos ya guardados.
    pub fn pending_epochs(&self, log: &Id32) -> Result<Vec<EpochId>> {
        let mut q = self.db.prepare(
            "SELECT DISTINCT epoch FROM pending WHERE log = ?1 AND epoch IS NOT NULL
             AND epoch NOT IN (SELECT id FROM epochs WHERE log = ?1)",
        )?;
        let rows = q.query_map(params![log], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Reintenta los eventos pendientes de `log`, por orden. Devuelve los
    /// que tuvieron efecto, ya con su contenido descifrado.
    pub fn apply_pending(&mut self, log: &Id32, now: u64) -> Result<Vec<(Id32, EventBody)>> {
        let tx = self.db.transaction()?;
        let Some(info) = log_info(&tx, log)? else {
            return Ok(Vec::new());
        };
        // Solo se mira lo que puede haber cambiado: no lo que espera a un
        // canal que sigue sin llegar, ni a una clave que sigue sin estar, ni
        // a una hora que aún no ha llegado.
        let rows: Vec<(i64, Id32, Vec<u8>, Option<i64>, Option<i64>)> = {
            let mut q = tx.prepare(
                "SELECT p.n, e.id, e.body, a.llegada, p.due FROM pending p JOIN events e ON e.n = p.n
                 LEFT JOIN arrivals a ON a.n = p.n
                 LEFT JOIN pending_channels w ON w.n = p.n
                 WHERE p.log = ?1 AND (w.channel IS NULL OR EXISTS(
                     SELECT 1 FROM channels c WHERE c.log = ?1 AND c.id = w.channel))
                 AND (p.epoch IS NULL OR EXISTS(
                     SELECT 1 FROM epochs k WHERE k.log = ?1 AND k.id = p.epoch))
                 AND (p.due IS NULL OR p.due <= ?2)
                 ORDER BY p.n",
            )?;
            q.query_map(params![log, sql_time(now)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        // Lo que no encuentra su mensaje no espera: queda apuntado a qué se
        // refiere y se aplica cuando ese mensaje llegue.
        for (n, id, body, llegada, due) in rows {
            let mut done = true;
            // Su hora ya llegó: si sigue esperando, es por otra cosa, y no
            // debe volver a salir como vencido. Si aún es por la hora, se
            // vuelve a apuntar abajo.
            if due.is_some() {
                tx.execute("UPDATE pending SET due = NULL WHERE n = ?1", params![n])?;
            }
            if let Some(mut b) = decode_body(&body) {
                let author = person_of(&tx, &b.author)?;
                let content = match &b.payload {
                    Payload::Sealed { epoch, data } => match epoch_key(&tx, log, epoch)? {
                        Some(key) => open_payload(&key, &b.log, &b.author, b.seq, data),
                        None => continue,
                    },
                    p if p.is_content() => Some(p.clone()),
                    _ => None,
                };
                if content == Some(Payload::Unknown) {
                    tx.execute(
                        "INSERT OR IGNORE INTO unknown(n, log) VALUES(?1, ?2)",
                        params![n, log],
                    )?;
                } else if let Some(content) = content {
                    let stored = content::Stored {
                        n,
                        id: &id,
                        log: &b.log,
                        author: &b.author,
                        person: &author,
                        seq: b.seq,
                        ts: b.ts,
                        shown: b.ts.min(llegada.map_or(now, |l| l as u64)),
                        now,
                    };
                    match content::touch(&tx, &stored, &content, info.is_server)? {
                        Outcome::Applied => {
                            b.payload = content;
                            out.push((id, b));
                        }
                        Outcome::TooBig => {
                            done = false;
                            // Si sigue siendo por la hora, se apunta cuándo
                            // vence: hasta entonces no se vuelve a mirar. Así
                            // también se apuntan los que esperaban de antes
                            // de esta columna.
                            tx.execute(
                                "UPDATE pending SET due = ?1 WHERE n = ?2",
                                params![content::due_at(b.ts, now).map(sql_time), n],
                            )?;
                        }
                        Outcome::NotReady => {
                            done = false;
                            if let Some(channel) = waits_for(&content) {
                                wait_for_channel(&tx, n, log, &channel)?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if done {
                unpend(&tx, n)?;
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// Servidores y conversaciones con algo que esperaba a su hora y ya le
    /// ha llegado: hay que llamar a `apply_pending` en cada uno.
    pub fn due_logs(&self, now: u64) -> Result<Vec<Id32>> {
        let mut q = self
            .db
            .prepare("SELECT DISTINCT log FROM pending WHERE due IS NOT NULL AND due <= ?1")?;
        let rows = q.query_map(params![sql_time(now)], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Cuándo vence lo próximo que espera a su hora, después de `now`, si
    /// hay algo.
    pub fn next_due(&self, now: u64) -> Result<Option<u64>> {
        let due: Option<i64> = self.db.query_row(
            "SELECT MIN(due) FROM pending WHERE due IS NOT NULL AND due > ?1",
            params![sql_time(now)],
            |r| r.get(0),
        )?;
        Ok(due.map(|d| d.max(0) as u64))
    }

    /// Hay eventos guardados que esta versión no sabe leer.
    pub fn has_unknown(&self) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM unknown LIMIT 1", [], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Rehace una tanda del contenido de antes de actualizar. Devuelve si
    /// queda más. `skip`: los registros que han fallado, hasta volver a abrir.
    pub fn redo_step(&mut self, skip: &mut HashSet<Id32>) -> Result<bool> {
        content::redo_step(&self.db, skip, content::REDO_LIVE)
    }

    /// Una sola vez, al actualizarse: apunta para recalcular (`recalc:`) los
    /// servidores donde alguien está fuera, porque cambió hasta dónde cuenta
    /// lo suyo (`orders::standing`). Donde no ha salido nadie no hay nada que
    /// cambie, y no se tocan. Apuntarlos y decir que ya se hizo van juntos;
    /// si se cierra después, `finish_batches` sigue con los que falten.
    fn mark_new_rule(&mut self) -> Result<()> {
        const FLAG: &str = "standing_rule";
        let tx = self.db.transaction()?;
        if tx.prepare_cached("SELECT 1 FROM meta WHERE key = ?1")?.exists(params![FLAG])? {
            return Ok(());
        }
        tx.execute(
            "INSERT OR IGNORE INTO meta(key, value)
             SELECT 'recalc:' || hex(log), log FROM (SELECT DISTINCT log FROM member_times WHERE gone > 0)",
            [],
        )?;
        tx.execute("INSERT INTO meta(key, value) VALUES(?1, X'31')", params![FLAG])?;
        tx.commit()?;
        Ok(())
    }

    /// Acaba lo que se quedó a medias si la página se cerró mientras
    /// recibía: recalcula las órdenes guardadas en una tanda que no acabó y
    /// aplica lo que esperaba un canal o una clave que ya están. Nadie
    /// vuelve a mandarlo: aquí consta como recibido.
    fn finish_batches(&mut self, me: &Id32, now: u64) -> Result<()> {
        let logs: Vec<Id32> = {
            let mut q = self.db.prepare("SELECT value FROM meta WHERE key LIKE 'recalc:%'")?;
            q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        // Cada uno en su transacción: si uno falla, sigue apuntado y se
        // reintenta al volver a abrir.
        for log in logs {
            let done = (|| -> Result<()> {
                let tx = self.db.transaction()?;
                recompute(&tx, &log, me)?;
                tx.commit()?;
                Ok(())
            })();
            if let Err(e) = done {
                warn!("no se pudieron recalcular las órdenes de {}: {e}", hex(&log));
            }
        }
        // Lo mismo que mira `apply_pending`, sin lo que espera a su hora: eso
        // lo despierta el nodo.
        let logs: Vec<Id32> = {
            let mut q = self.db.prepare(
                "SELECT DISTINCT p.log FROM pending p
                 LEFT JOIN pending_channels w ON w.n = p.n
                 WHERE p.due IS NULL
                 AND (w.channel IS NULL OR EXISTS(
                     SELECT 1 FROM channels c WHERE c.log = p.log AND c.id = w.channel))
                 AND (p.epoch IS NULL OR EXISTS(
                     SELECT 1 FROM epochs k WHERE k.log = p.log AND k.id = p.epoch))",
            )?;
            q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for log in logs {
            if let Err(e) = self.apply_pending(&log, now) {
                warn!("no se pudo aplicar lo que esperaba en {}: {e}", hex(&log));
            }
        }
        Ok(())
    }

    /// Vuelve a intentar los eventos que una versión anterior guardó sin
    /// entender. Se llama al arrancar: tras actualizar, lo que ahora sí se
    /// sabe leer se aplica, por orden de llegada.
    pub fn retry_unknown(&mut self, me: &Id32, now: u64) -> Result<()> {
        // Preparar una base de una versión anterior no debe impedir abrir:
        // si algo falla se apunta y se reintenta al volver a abrir.
        if let Err(e) = content::fill_targets(&self.db, now) {
            warn!("no se pudo apuntar el contenido de antes: {e}");
        }
        // Antes que las órdenes: lo que se prepare ahora ya sale con la regla
        // de ahora, y se quita solo de lo apuntado.
        if let Err(e) = self.mark_new_rule() {
            warn!("no se pudo apuntar lo que hay que recalcular: {e}");
        }
        // Con las órdenes ya al día se sabe qué cuenta: el contenido de antes
        // se rehace con la regla nueva con la app ya abierta (`redo_step`).
        // Si alguna no se pudo preparar, no se rehace nada: se haría con lo
        // que cuenta mal y se borrarían las marcas. Se deja para el siguiente
        // arranque.
        match fill_orders(&self.db, me) {
            Ok(true) => {}
            Ok(false) => {
                warn!("faltan órdenes de antes por preparar: el contenido se rehará al volver a abrir")
            }
            Err(e) => warn!("no se pudieron preparar las órdenes de antes: {e}"),
        }
        if let Err(e) = self.finish_batches(me, now) {
            warn!("no se pudo acabar lo que quedó a medias: {e}");
        }
        let tx = self.db.transaction()?;
        let rows: Vec<(i64, Id32, Vec<u8>, Vec<u8>, Option<Vec<u8>>)> = {
            let mut q = tx.prepare(
                "SELECT u.n, e.id, e.body, e.sig, e.pq_sig FROM unknown u
                 JOIN events e ON e.n = u.n ORDER BY u.n",
            )?;
            q.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut logs = Vec::new();
        for (n, id, body, sig, pq_sig) in rows {
            let Some(decoded) = decode_body(&body) else {
                continue;
            };
            if decoded.payload == Payload::Unknown {
                continue;
            }
            let raw = SignedEvent {
                body,
                sig,
                pq_sig: pq_sig.unwrap_or_default(),
            };
            let ev = Event::stored(id, decoded, raw);
            let b = &ev.body;
            let info = log_info(&tx, &b.log)?;
            let is_server = info.as_ref().is_some_and(|i| i.is_server);
            let step = match &info {
                Some(info) => match apply_event(&tx, &ev, info, false, me, n, now)? {
                    Effect::Go { step, .. } => step,
                    Effect::Stop(_) => None,
                },
                None => None,
            };
            let pend = |epoch: Option<EpochId>| {
                tx.execute(
                    "INSERT OR IGNORE INTO pending(n, log, epoch) VALUES(?1, ?2, ?3)",
                    params![n, b.log, epoch],
                )
            };
            match step {
                Some(Step::Unknown) => continue,
                Some(Step::Pending(epoch)) => {
                    pend(epoch)?;
                }
                // Ya está guardado: espera a su hora aunque su autor tenga
                // mucho esperando, o se perdería.
                Some(Step::Early(due)) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO pending(n, log, epoch, due) VALUES(?1, ?2, NULL, ?3)",
                        params![n, b.log, sql_time(due)],
                    )?;
                }
                // Una orden que antes no se entendía cuenta con las demás.
                None if is_server && is_order(&b.payload) => {
                    let known = known_of(&ev.raw.body);
                    let added = match &b.payload {
                        Payload::MemberAdd { member } => Some(*member),
                        _ => None,
                    };
                    tx.execute(
                        "INSERT OR IGNORE INTO orders(n, log, author, seq, list, added)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                        params![n, b.log, b.author.0, b.seq as i64, known.is_some(), added],
                    )?;
                    if let Some(known) = known {
                        store_known(&tx, &ev, &known)?;
                    }
                    recompute(&tx, &b.log, me)?;
                }
                // Le falta su canal: espera como si acabara de llegar. Ya está
                // guardado, así que aunque la espera esté llena no se rechaza:
                // espera igual, o se perdería.
                Some(Step::NotReady(waits) | Step::Full(waits)) if is_server => {
                    pend(None)?;
                    if let Some(channel) = waits {
                        wait_for_channel(&tx, n, &b.log, &channel)?;
                    }
                }
                _ => {}
            }
            tx.execute("DELETE FROM unknown WHERE n = ?1", params![n])?;
            if !logs.contains(&b.log) {
                logs.push(b.log);
            }
        }
        tx.commit()?;
        // Lo que esperaba a alguno de esos eventos ya puede aplicarse.
        for log in logs {
            self.apply_pending(&log, now)?;
        }
        Ok(())
    }

    /// Valida un evento con la firma ya comprobada y lo incorpora.
    pub fn ingest(&mut self, ev: &Event, me: &Id32, now: u64) -> Result<Ingest> {
        let defer = self.batch.is_some();
        self.ingest_now(ev, me, now, defer)
    }

    fn ingest_now(&mut self, ev: &Event, me: &Id32, now: u64, defer: bool) -> Result<Ingest> {
        note_host(&self.db, ev)?;
        let tx = self.db.transaction()?;
        let mut full = false;
        let out = ingest_tx(&tx, ev, me, now, &mut full, defer)?;
        if let Ingest::Applied(a) = &out {
            tx.commit()?;
            if a.deferred
                && let Some(batch) = &mut self.batch
            {
                let orders = batch.entry(ev.body.log).or_default();
                if is_order(&ev.body.payload) {
                    orders.push((a.n, ev.clone()));
                }
            }
        }
        if full {
            self.refused.insert(ev.body.log);
        }
        Ok(out)
    }

    /// Empieza una tanda: las órdenes que lleguen se recalculan una sola vez
    /// por servidor, en `end_batch`.
    pub fn begin_batch(&mut self) {
        self.batch.get_or_insert_with(BTreeMap::new);
    }

    /// Acaba la tanda: recalcula cada servidor que recibió órdenes y dice qué
    /// cambió en cada uno. Si uno falla, sigue con los demás.
    pub fn end_batch(&mut self, me: &Id32) -> Vec<BatchDone> {
        let logs = self.batch.take().unwrap_or_default();
        let mut out = Vec::new();
        for (log, orders) in logs {
            let done = (|| -> Result<(Option<Changes>, HashSet<i64>)> {
                let tx = self.db.transaction()?;
                let done = recompute(&tx, &log, me)?;
                tx.commit()?;
                Ok(done)
            })();
            match done {
                Ok((changes, valid)) => out.push(BatchDone {
                    log,
                    changes,
                    valid: orders.into_iter().filter(|(n, _)| valid.contains(n)).map(|(_, ev)| ev).collect(),
                }),
                Err(e) => warn!("no se pudieron recalcular las órdenes de {}: {e}", hex(&log)),
            }
        }
        out
    }

    /// Si de ese servidor se rechazó algo por tener la espera llena desde
    /// la última vez que se preguntó. Se llama cuando se hace sitio, para
    /// volver a pedirlo.
    pub fn take_refused(&mut self, log: &Id32) -> bool {
        self.refused.remove(log)
    }

    // ── Invitaciones ────────────────────────────────────────────────────

    pub fn create_invite(
        &mut self,
        log: &Id32,
        token: &[u8; 16],
        now: u64,
        expires: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO invites(token, log, created, expires, max_uses)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![token, log, now as i64, expires.map(|e| e as i64), max_uses],
        )?;
        Ok(())
    }

    /// Si esa invitación mía sigue valiendo: existe, no ha caducado y le
    /// quedan usos.
    /// Quién de los miembros hizo esa invitación, si no es mía y la guardo
    /// porque alojo el servidor.
    pub fn invite_by(&self, token: &[u8; 16]) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row("SELECT by FROM invites WHERE token = ?1", params![token], |r| {
                r.get(0)
            })
            .optional()?
            .flatten())
    }

    /// Mis invitaciones a un servidor que siguen valiendo, para dárselas al
    /// equipo que lo aloja: contraseña, cuándo caduca y cuántas veces sirve.
    pub fn invites_to_share(
        &self,
        log: &Id32,
        now: u64,
    ) -> Result<Vec<([u8; 16], Option<u64>, Option<u32>)>> {
        let mut q = self.db.prepare(
            "SELECT token, expires, max_uses FROM invites
             WHERE log = ?1 AND by IS NULL AND voided = 0
             AND (expires IS NULL OR expires > ?2)
             AND (max_uses IS NULL OR uses < max_uses)
             ORDER BY created DESC LIMIT 100",
        )?;
        let rows = q.query_map(params![log, now as i64], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<i64>>(1)?.map(|e| e as u64),
                r.get(2)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Alojo el servidor: estas son las invitaciones de `by` que valen. Las
    /// suyas que ya no estén dejan de servir; de las que siguen se conserva
    /// cuántas veces se usaron.
    pub fn set_member_invites(
        &mut self,
        log: &Id32,
        by: &Id32,
        device: &DeviceId,
        invites: &[([u8; 16], Option<u64>, Option<u32>)],
        now: u64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let old: Vec<[u8; 16]> = {
            let mut q = tx.prepare(
                "SELECT token FROM invites
                 WHERE log = ?1 AND by = ?3 AND COALESCE(device, by) = ?2",
            )?;
            q.query_map(params![log, device.0, by], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for token in old {
            if !invites.iter().any(|(t, ..)| *t == token) {
                tx.execute("DELETE FROM invites WHERE token = ?1", params![token])?;
            }
        }
        for (token, expires, max_uses) in invites {
            tx.execute(
                "INSERT OR IGNORE INTO invites(token, log, created, expires, max_uses, by, device)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![token, log, now as i64, expires.map(|e| e as i64), max_uses, by, device.0],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Dejo de alojar el servidor: las invitaciones de los demás ya no
    /// pasan por aquí.
    pub fn drop_member_invites(&self, log: &Id32) -> Result<()> {
        self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND by IS NOT NULL",
            params![log],
        )?;
        Ok(())
    }

    /// Lo más que puede ocupar un archivo que se envíe ahora a `log`.
    pub fn file_limit(&self, log: &Id32, now: u64) -> Result<u64> {
        let is_server = self.log_info(log)?.is_some_and(|i| i.is_server);
        file_limit_at(&self.db, log, is_server, now)
    }

    /// Lo que ocupan en este equipo los archivos de un servidor.
    pub fn server_files_bytes(&self, log: &Id32) -> Result<u64> {
        let Some(files) = &self.files else {
            return Ok(0);
        };
        let mut q = self.db.prepare(
            "SELECT DISTINCT file_id FROM messages WHERE log = ?1 AND file_id IS NOT NULL",
        )?;
        let rows = q.query_map(params![log], |r| r.get::<_, Id32>(0))?;
        let mut total = 0;
        for row in rows {
            total += files.stored_bytes(&row?);
        }
        Ok(total)
    }

    /// En qué equipo se aloja un servidor, si en alguno. Es siempre del dueño.
    pub fn host_of(&self, log: &Id32) -> Result<Option<DeviceId>> {
        let host: Option<(Option<[u8; 32]>, Id32)> = self
            .db
            .query_row(
                "SELECT host, owner FROM logs WHERE id = ?1 AND kind = 1",
                params![log],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        // Un equipo dado de baja ya no aloja nada, lo diga quien lo diga.
        match host {
            Some((Some(host), owner)) if !self.is_revoked(&owner, &DeviceId(host))? => {
                Ok(Some(DeviceId(host)))
            }
            _ => Ok(None),
        }
    }

    pub fn invite_ok(&self, log: &Id32, token: &[u8; 16], now: u64) -> Result<bool> {
        let made: Option<Option<(Id32, [u8; 32])>> = self
            .db
            .query_row(
                "SELECT by, COALESCE(device, by) FROM invites
                 WHERE token = ?1 AND log = ?2 AND voided = 0
                 AND (expires IS NULL OR expires > ?3)
                 AND (max_uses IS NULL OR uses < max_uses)",
                params![token, log, now as i64],
                |r| Ok(r.get::<_, Option<Id32>>(0)?.zip(r.get(1)?)),
            )
            .optional()?;
        // Se mira al usarla: da igual si la baja llegó antes o después.
        Ok(match made {
            Some(Some((by, device))) => !self.is_revoked(&by, &DeviceId(device))?,
            Some(None) => true,
            None => false,
        })
    }

    /// Apunta que alguien entró con esa invitación.
    pub fn invite_used(&mut self, token: &[u8; 16]) -> Result<()> {
        self.db.execute(
            "UPDATE invites SET uses = uses + 1 WHERE token = ?1",
            params![token],
        )?;
        Ok(())
    }

    /// Mis invitaciones a un servidor que siguen valiendo, de la más
    /// reciente a la más antigua. Las caducadas o agotadas se borran. Las
    /// anuladas por la baja de un equipo siguen saliendo, marcadas, hasta que
    /// las quite: si no, no habría forma de saberlo.
    pub fn invites(&mut self, log: &Id32, now: u64) -> Result<Vec<InviteRow>> {
        self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND by IS NULL
             AND ((expires IS NOT NULL AND expires <= ?2)
                  OR (max_uses IS NOT NULL AND uses >= max_uses))",
            params![log, now as i64],
        )?;
        let mut q = self.db.prepare(
            "SELECT token, created, expires, max_uses, uses, voided FROM invites
             WHERE log = ?1 AND by IS NULL ORDER BY created DESC, rowid DESC",
        )?;
        let rows = q.query_map(params![log], |r| {
            Ok(InviteRow {
                token: r.get(0)?,
                created: r.get::<_, i64>(1)? as u64,
                expires: r.get::<_, Option<i64>>(2)?.map(|e| e as u64),
                max_uses: r.get(3)?,
                uses: r.get(4)?,
                voided: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Anula una invitación mía. Devuelve si existía.
    pub fn delete_invite(&mut self, log: &Id32, token: &[u8; 16]) -> Result<bool> {
        Ok(self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND token = ?2 AND by IS NULL",
            params![log, token],
        )? > 0)
    }

    /// Si cualquier miembro puede enviar ahora archivos a ese servidor.
    pub fn files_open(&self, log: &Id32, now: u64) -> Result<bool> {
        files_open_at(&self.db, log, now)
    }

    /// Si `id` puede enviar ahora un archivo a ese chat.
    pub fn can_send_files(&self, log: &Id32, id: &Id32, now: u64) -> Result<bool> {
        let is_server = self.log_info(log)?.is_some_and(|i| i.is_server);
        Ok(!is_server || may_send_files(&self.db, log, id, now)?)
    }

    /// De quién se descargan solas las imágenes: `all`, `contacts` o `none`.
    pub fn auto_images(&self) -> Result<&'static str> {
        let saved = self.setting(AUTO_IMAGES)?;
        Ok(AUTO_IMAGES_MODES
            .into_iter()
            .find(|mode| Some(*mode) == saved.as_deref())
            .unwrap_or("all"))
    }

    /// Si las imágenes que `author` envía a `log` se descargan y se enseñan
    /// solas. Con el ajuste en `all` se exceptúa a quien acaba de entrar a
    /// un servidor y no es contacto mío ni lo gestiona: es desde donde un
    /// desconocido puede hacer llegar una imagen a mucha gente a la vez.
    pub fn trusts_images(&self, log: &Id32, author: &Id32, me: &Id32, now: u64) -> Result<bool> {
        if author == me {
            return Ok(true);
        }
        let mode = self.auto_images()?;
        if mode == "none" {
            return Ok(false);
        }
        let contact: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM logs WHERE kind = 0 AND peer = ?1)",
            params![author],
            |r| r.get(0),
        )?;
        if contact || mode == "contacts" {
            return Ok(contact);
        }
        let Some(info) = self.log_info(log)?.filter(|i| i.is_server) else {
            return Ok(true);
        };
        if info.owner.as_ref() == Some(author) || is_admin(&self.db, log, author)? {
            return Ok(true);
        }
        let added: Option<i64> = self
            .db
            .query_row(
                "SELECT added FROM member_times WHERE log = ?1 AND member = ?2",
                params![log, author],
                |r| r.get(0),
            )
            .optional()?;
        Ok(added.is_none_or(|added| (added as u64).saturating_add(NEWCOMER_MS) <= now))
    }

    /// Mis registros que siguen en uso.
    pub fn live_logs(&self) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare("SELECT id FROM logs WHERE gone = 0")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si en ese servidor solo invitan el dueño y los administradores.
    pub fn invites_closed(&self, log: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT invites_closed FROM logs WHERE id = ?1",
                params![log],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some_and(|c| c != 0))
    }

    // ── Permisos ────────────────────────────────────────────────────────

    /// Si `id` es ahora administrador de ese servidor.
    pub fn is_admin(&self, log: &Id32, id: &Id32) -> Result<bool> {
        is_admin(&self.db, log, id)
    }

    /// Si `id` puede gestionar canales e invitaciones: el dueño y los
    /// administradores.
    pub fn can_manage(&self, log: &Id32, id: &Id32) -> Result<bool> {
        let Some(info) = self.log_info(log)?.filter(|i| i.is_server) else {
            return Ok(false);
        };
        Ok(info.owner.as_ref() == Some(id)
            || (self.is_member(log, id)? && self.is_admin(log, id)?))
    }

    /// Número del último evento de ese autor que tengo en ese registro.
    pub fn author_seq(&self, log: &Id32, author: &AuthorId) -> Result<u64> {
        max_seq(&self.db, log, author)
    }

    /// Lo que le falta a alguien a quien expulsaron para enterarse: los
    /// eventos del dueño hasta su expulsión. Vacío si `peer` no salió así.
    pub fn kick_events(
        &self,
        log: &Id32,
        peer: &Id32,
        theirs: &[(AuthorId, u64)],
    ) -> Result<Vec<SignedEvent>> {
        let kick: Option<(AuthorId, i64)> = self
            .db
            .query_row(
                "SELECT e.author, e.seq FROM member_times t JOIN events e ON e.id = t.kick
                 WHERE t.log = ?1 AND t.member = ?2 AND t.gone > t.added
                 AND NOT EXISTS(SELECT 1 FROM members m
                                WHERE m.log = t.log AND m.member = t.member)",
                params![log, peer],
                |r| Ok((AuthorId(r.get(0)?), r.get(1)?)),
            )
            .optional()?;
        let Some((author, seq)) = kick else {
            return Ok(Vec::new());
        };
        let have = theirs
            .iter()
            .find(|(a, _)| *a == author)
            .map_or(0, |(_, s)| *s);
        let mut q = self.db.prepare(
            "SELECT body, sig, pq_sig FROM events
             WHERE log = ?1 AND author = ?2 AND seq > ?3 AND seq <= ?4
             AND pq_sig IS NOT NULL ORDER BY seq",
        )?;
        let rows = q.query_map(params![log, author.0, have as i64, seq], |r| {
            Ok(SignedEvent {
                body: r.get(0)?,
                sig: r.get(1)?,
                pq_sig: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Vuelve a esconder un servidor al que intenté volver sin conseguirlo.
    pub fn hide_if_outside(&mut self, log: &Id32, me: &Id32) -> Result<()> {
        let tx = self.db.transaction()?;
        let outside = tx.execute(
            "UPDATE logs SET gone = 1 WHERE id = ?1 AND kind = 1
             AND NOT EXISTS(SELECT 1 FROM members WHERE log = ?1 AND member = ?2)",
            params![log, me],
        )?;
        if outside > 0 {
            drop_drafts(&tx, log)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Pido entrar en un servidor a una persona, por alguno de `devices`.
    /// Con `first`, vale que conteste el equipo que tiene su misma clave.
    pub fn add_pending_join(
        &mut self,
        log: &Id32,
        token: &[u8; 16],
        inviter: &Id32,
        first: bool,
        devices: &[DeviceId],
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        ensure_peer(&tx, inviter)?;
        // Si había salido de ese servidor, vuelvo a querer lo suyo.
        tx.execute("UPDATE logs SET gone = 0 WHERE id = ?1", params![log])?;
        tx.execute(
            "INSERT OR REPLACE INTO pending_joins(log, token, inviter, first)
             VALUES(?1, ?2, ?3, ?4)",
            params![log, token, inviter, first],
        )?;
        tx.execute("DELETE FROM join_via WHERE log = ?1", params![log])?;
        for device in devices {
            tx.execute(
                "INSERT OR IGNORE INTO join_via(log, device) VALUES(?1, ?2)",
                params![log, device.0],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Un equipo de esa persona me niega la entrada. Devuelve si ya no queda
    /// ninguno al que pedírsela, y entonces la solicitud se borra.
    pub fn join_denied(&mut self, log: &Id32, inviter: &Id32, device: &DeviceId) -> Result<bool> {
        if !self.pending_joins_for(inviter, true)?.iter().any(|(l, _)| l == log) {
            return Ok(false);
        }
        self.db.execute(
            "DELETE FROM join_via WHERE log = ?1 AND device = ?2",
            params![log, device.0],
        )?;
        let left = self
            .db
            .prepare_cached("SELECT 1 FROM join_via WHERE log = ?1")?
            .exists(params![log])?;
        if !left {
            self.remove_pending_join(log)?;
        }
        Ok(!left)
    }

    pub fn remove_pending_join(&mut self, log: &Id32) -> Result<()> {
        self.db
            .execute("DELETE FROM pending_joins WHERE log = ?1", params![log])?;
        self.db
            .execute("DELETE FROM join_via WHERE log = ?1", params![log])?;
        Ok(())
    }

    /// Solicitudes de ingreso que aún esperan a que `inviter` responda. Sin
    /// `certified`, solo las que puede recibir su primer equipo.
    pub fn pending_joins_for(&self, inviter: &Id32, certified: bool) -> Result<Vec<(Id32, [u8; 16])>> {
        let mut q = self
            .db
            .prepare("SELECT log, token FROM pending_joins WHERE inviter = ?1 AND (first OR ?2)")?;
        let rows = q.query_map(params![inviter, certified], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ── Consultas para la interfaz ──────────────────────────────────────

    /// Conversaciones directas con otras personas; la de notas privadas, que
    /// es conmigo mismo, no cuenta como contacto.
    pub fn contacts(&self, me: &Id32, online: impl Fn(&Id32) -> bool) -> Result<Vec<ContactView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT l.peer, l.id, p.name,
                    COALESCE((SELECT MAX(ts) FROM messages m WHERE m.log = l.id), l.created),
                    {avatar}, COALESCE(p.status, 0), COALESCE(p.status_text, ''),
                    EXISTS(SELECT 1 FROM meta WHERE key = 'new:' || hex(l.id))
             FROM logs l LEFT JOIN peers p ON p.id = l.peer
             WHERE l.kind = 0 AND l.peer != ?1
             ORDER BY 4 DESC",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![me], |r| {
            let peer: Id32 = r.get(0)?;
            let chat: Id32 = r.get(1)?;
            let name: Option<String> = r.get(2)?;
            let avatar: Option<Id32> = r.get(4)?;
            let (online, status, status_text) = presence(online(&peer), r.get(5)?, r.get(6)?);
            Ok(ContactView {
                id: hex(&peer),
                chat: hex(&chat),
                name: name.unwrap_or_else(|| fallback_name(&peer)),
                online,
                status,
                status_text,
                last_ts: r.get::<_, i64>(3)? as u64,
                avatar: avatar.as_ref().map(|h| hex(h)),
                is_new: r.get(7)?,
                handle: String::new(),
                activity: None,
                raw: peer,
            })
        })?;
        let mut out: Vec<ContactView> = rows.collect::<rusqlite::Result<_>>()?;
        for contact in &mut out {
            contact.handle = self.peer_handle(&contact.raw)?;
        }
        // Si dos contactos coinciden, se distinguen por su clave.
        let mut seen: HashMap<String, u32> = HashMap::new();
        for contact in &out {
            *seen.entry(contact.handle.clone()).or_default() += 1;
        }
        for contact in &mut out {
            if seen[&contact.handle] > 1 {
                contact.handle = format!("{}#{}", contact.handle, handle_suffix(&contact.raw));
            }
        }
        Ok(out)
    }

    // ── Los @ ───────────────────────────────────────────────────────────

    /// El @ que eligió alguien (lo último que dijo en cualquier registro)
    /// o, si no ha elegido, el que sale de su nombre.
    pub fn peer_handle(&self, id: &Id32) -> Result<String> {
        let claimed: Option<String> = self
            .db
            .query_row(
                "SELECT handle FROM handles WHERE member = ?1 ORDER BY ts DESC LIMIT 1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(handle) = claimed.filter(|h| valid_handle(h)) {
            return Ok(handle);
        }
        let name: Option<String> = self
            .db
            .query_row("SELECT name FROM peers WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(handle_from_name(&name.unwrap_or_default(), id))
    }

    /// Mi @: el que elegí o el que sale de mi nombre, y si lo elegí.
    pub fn own_handle(&self, me: &Id32) -> Result<(String, bool)> {
        match self.setting(OWN_HANDLE)?.filter(|h| valid_handle(h)) {
            Some(handle) => Ok((handle, !self.flag(HANDLE_AUTO)?)),
            None => Ok((handle_from_name(&self.own_profile(me)?.name, me), false)),
        }
    }

    /// Guarda mi @; `auto` si no lo elegí yo sino que salió de mi nombre.
    pub fn set_own_handle(&self, handle: &str, auto: bool) -> Result<()> {
        self.set_setting(OWN_HANDLE, Some(handle))?;
        self.set_flag(HANDLE_AUTO, auto)
    }

    /// El @ que me corresponde por mi nombre, si aún no tengo ninguno y ya
    /// tengo nombre: se toma como mío para que conste desde cuándo lo uso.
    pub fn claim_handle(&self, me: &Id32) -> Result<bool> {
        let name = self.own_profile(me)?.name;
        if self.setting(OWN_HANDLE)?.is_some() || !valid_name(&name) {
            return Ok(false);
        }
        self.set_own_handle(&handle_from_name(&name, me), true)?;
        Ok(true)
    }

    /// Mi @, si lo elegí y en `log` aún no consta: hay que decirlo allí.
    /// En una conversación directa solo cuando ya hay algo escrito o voy a
    /// escribir (`sending`): no se abre un chat solo para decir el @.
    pub fn stale_handle(&self, log: &Id32, me: &Id32, sending: bool) -> Result<Option<String>> {
        let Some(own) = self.setting(OWN_HANDLE)?.filter(|h| valid_handle(h)) else {
            return Ok(None);
        };
        let Some(info) = self.log_info(log)? else {
            return Ok(None);
        };
        let open = if info.is_server {
            !log_gone(&self.db, log)? && is_member(&self.db, log, me)?
        } else {
            info.peer.is_some_and(|p| &p != me)
                && (sending
                    || self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM events WHERE log = ?1)",
                    params![log],
                    |r| r.get(0),
                )?)
        };
        if !open {
            return Ok(None);
        }
        let said: Option<String> = self
            .db
            .query_row(
                "SELECT handle FROM handles WHERE log = ?1 AND member = ?2",
                params![log, me],
                |r| r.get(0),
            )
            .optional()?;
        Ok((said.as_ref() != Some(&own)).then_some(own))
    }

    /// Todos los registros en los que estoy.
    pub fn open_logs(&self) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare("SELECT id FROM logs WHERE gone = 0")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Con qué @ se ve a cada miembro de un servidor. Si dos coinciden, lo
    /// conserva quien lo tenía antes y el otro queda marcado.
    pub fn server_handles(&self, log: &Id32) -> Result<HashMap<Id32, HandleInfo>> {
        struct Row {
            id: Id32,
            base: String,
            handle: String,
            since: i64,
            fixed: bool,
        }
        let mut q = self.db.prepare(
            "SELECT m.member, p.name, h.handle, COALESCE(h.ts, 0), f.handle, COALESCE(f.ts, 0),
                    COALESCE(t.added, 0)
             FROM members m
             LEFT JOIN peers p ON p.id = m.member
             LEFT JOIN handles h ON h.log = m.log AND h.member = m.member
             LEFT JOIN handle_fixes f ON f.log = m.log AND f.member = m.member
             LEFT JOIN member_times t ON t.log = m.log AND t.member = m.member
             WHERE m.log = ?1",
        )?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let own: Option<String> = r.get(2)?;
            let own_ts: i64 = r.get(3)?;
            let fix: Option<String> = r.get(4)?;
            let fix_ts: i64 = r.get(5)?;
            let added: i64 = r.get(6)?;
            let base = own
                .filter(|h| valid_handle(h))
                .unwrap_or_else(|| handle_from_name(&name.unwrap_or_default(), &id));
            Ok(match fix.filter(|f| fix_ts > own_ts && valid_handle(f)) {
                Some(handle) => Row { id, base, handle, since: fix_ts, fixed: true },
                // Quien lo eligió va por delante de quien solo lo tiene
                // porque sale de su nombre.
                None if own_ts > 0 => Row { id, handle: base.clone(), base, since: own_ts.max(added), fixed: false },
                None => Row { id, handle: base.clone(), base, since: DERIVED_SINCE.saturating_add(added), fixed: false },
            })
        })?;
        let mut rows: Vec<Row> = rows.collect::<rusqlite::Result<_>>()?;
        rows.sort_by(|a, b| (&a.handle, a.since, &a.id).cmp(&(&b.handle, b.since, &b.id)));
        let mut out = HashMap::with_capacity(rows.len());
        let mut last: Option<String> = None;
        for row in rows {
            let clash = last.as_ref() == Some(&row.handle);
            last = Some(row.handle.clone());
            out.insert(
                row.id,
                HandleInfo {
                    base: row.base,
                    handle: row.handle,
                    clash,
                    fixed: row.fixed,
                },
            );
        }
        Ok(out)
    }

    /// Gente de mis servidores cuyo @ empieza por `name`; con `suffix`,
    /// solo aquellos cuya clave empieza así.
    pub fn find_people(&self, me: &Id32, name: &str, suffix: Option<&str>) -> Result<Vec<PersonView>> {
        let servers: Vec<(Id32, String)> = {
            let mut q = self
                .db
                .prepare("SELECT id, name FROM logs WHERE kind = 1 AND gone = 0 ORDER BY created")?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut found: Vec<(Id32, PersonView)> = Vec::new();
        for (log, server) in servers {
            for (id, info) in self.server_handles(&log)? {
                let hit = info.handle.starts_with(name) || info.base.starts_with(name);
                if &id == me || !hit || suffix.is_some_and(|s| !hex(&id).starts_with(s)) {
                    continue;
                }
                if let Some((_, person)) = found.iter_mut().find(|(i, _)| *i == id) {
                    person.servers.push(server.clone());
                    continue;
                }
                let (peer_name, avatar): (Option<String>, Option<Id32>) = self.db.query_row(
                    &format!(
                        "SELECT p.name, {avatar} FROM peers p WHERE p.id = ?1",
                        avatar = if_present("p.avatar")
                    ),
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let is_contact: bool = self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM logs WHERE kind = 0 AND peer = ?1)",
                    params![id],
                    |r| r.get(0),
                )?;
                found.push((
                    id,
                    PersonView {
                        id: hex(&id),
                        name: peer_name.unwrap_or_else(|| fallback_name(&id)),
                        avatar: avatar.as_ref().map(|h| hex(h)),
                        exact: info.handle == name || info.base == name,
                        handle: info.shown(&id),
                        servers: vec![server.clone()],
                        is_contact,
                    },
                ));
            }
        }
        let mut out: Vec<PersonView> = found.into_iter().map(|(_, p)| p).collect();
        out.sort_by(|a, b| (!a.exact, a.name.to_lowercase(), &a.id).cmp(&(!b.exact, b.name.to_lowercase(), &b.id)));
        out.truncate(20);
        Ok(out)
    }

    /// Si comparto algún servidor con `peer`.
    /// Lo que sé de alguien para enseñarlo fuera de un chat: nombre, foto,
    /// mi conversación directa con él y los servidores que compartimos.
    #[allow(clippy::type_complexity)]
    pub fn person(&self, peer: &Id32) -> Result<(String, Option<Id32>, Option<Id32>, Vec<String>)> {
        let found: Option<(Option<String>, Option<Id32>)> = self
            .db
            .query_row(
                &format!(
                    "SELECT p.name, {avatar} FROM peers p WHERE p.id = ?1",
                    avatar = if_present("p.avatar")
                ),
                params![peer],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (name, avatar) = found.unwrap_or((None, None));
        let chat: Option<Id32> = self
            .db
            .query_row(
                "SELECT id FROM logs WHERE kind = 0 AND peer = ?1",
                params![peer],
                |r| r.get(0),
            )
            .optional()?;
        let mut q = self.db.prepare(
            "SELECT l.name FROM members m JOIN logs l ON l.id = m.log
             WHERE m.member = ?1 AND l.kind = 1 AND l.gone = 0 ORDER BY l.created",
        )?;
        let servers = q
            .query_map(params![peer], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((name.unwrap_or_else(|| fallback_name(peer)), avatar, chat, servers))
    }

    pub fn shares_server(&self, peer: &Id32) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM members m JOIN logs l ON l.id = m.log
                           WHERE m.member = ?1 AND l.kind = 1 AND l.gone = 0)",
            params![peer],
            |r| r.get(0),
        )?)
    }

    /// Canal de un mensaje.
    pub fn message_channel(&self, log: &Id32, id: &Id32) -> Result<Option<ChannelId>> {
        Ok(self
            .db
            .query_row(
                "SELECT channel FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Da por leído todo lo que ha llegado hasta ahora a un chat o canal.
    pub fn mark_read(&self, log: &Id32, channel: &ChannelId) -> Result<()> {
        self.db.execute(
            "INSERT INTO reads(log, channel, n)
             VALUES(?1, ?2, (SELECT COALESCE(MAX(n), 0) FROM events))
             ON CONFLICT(log, channel) DO UPDATE SET n = excluded.n",
            params![log, channel],
        )?;
        // Quien me escribió por primera vez deja de ser una novedad.
        self.db.execute(
            "DELETE FROM meta WHERE key = 'new:' || hex(?1)",
            params![log],
        )?;
        Ok(())
    }

    /// Apunta como nuevo un evento recién guardado de un servidor si su hora
    /// no es posterior a mi entrada: quien lo escribió tiene el reloj atrasado,
    /// o fue en ese mismo milisegundo. Solo para lo que me da en vivo el
    /// equipo que lo firma: los demás reenvían también historial.
    pub fn note_late(&self, id: &Id32, log: &Id32, ts: u64) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO late(n, log)
             SELECT e.n, e.log FROM events e JOIN logs l ON l.id = e.log
             WHERE e.id = ?1 AND l.id = ?2 AND l.kind = ?3 AND l.created >= ?4",
            params![id, log, KIND_SERVER, ts.min(i64::MAX as u64) as i64],
        )?;
        Ok(())
    }

    /// Lo último de cada conversación directa y de cada canal con mensajes
    /// por leer, con cuántos son.
    pub fn inbox(&self, me: &Id32) -> Result<Vec<InboxView>> {
        let mut out: Vec<(Id32, ChannelId, bool, u32, u32)> = Vec::new();
        {
            // Lo de un servidor anterior a mi entrada no cuenta: es historial.
            // Lo que llegó después sí, diga la hora que diga (`note_late`).
            let mut q = self.db.prepare(
                "SELECT m.log, m.channel, l.kind, COUNT(*),
                        COALESCE(SUM(EXISTS(SELECT 1 FROM mentions x WHERE x.message = m.id
                                            AND (x.who = ?1 OR x.who = X''))), 0)
                 FROM messages m
                 JOIN events e ON e.id = m.id
                 JOIN logs l ON l.id = m.log
                 LEFT JOIN reads r ON r.log = m.log AND r.channel = m.channel
                 WHERE m.author != ?1 AND e.n > COALESCE(r.n, 0) AND l.gone = 0
                   AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(l.id))
                   AND (m.thread IS NULL
                        OR EXISTS(SELECT 1 FROM messages t WHERE t.author = ?1
                                  AND (t.id = m.thread OR t.thread = m.thread))
                        OR EXISTS(SELECT 1 FROM tasks k WHERE k.id = m.thread
                                  AND (k.author = ?1 OR k.assignee = ?1))
                        OR EXISTS(SELECT 1 FROM wiki w WHERE w.id = m.thread AND w.author = ?1)
                        OR EXISTS(SELECT 1 FROM mentions x WHERE x.message = m.id
                                  AND (x.who = ?1 OR x.who = X'')))
                   AND (l.kind = ?2 OR ((m.ts > l.created OR EXISTS(SELECT 1 FROM late t WHERE t.n = e.n))
                        AND EXISTS(
                        SELECT 1 FROM channels c
                        WHERE c.log = m.log AND c.id = m.channel AND c.deleted = 0)))
                 GROUP BY m.log, m.channel",
            )?;
            let mut rows = q.query(params![me, KIND_DM])?;
            while let Some(r) = rows.next()? {
                let dm = r.get::<_, i64>(2)? == KIND_DM;
                out.push((r.get(0)?, r.get(1)?, dm, r.get(3)?, r.get(4)?));
            }
        }
        {
            // Las conversaciones directas van todas, tengan o no algo nuevo.
            let mut q = self.db.prepare("SELECT id FROM logs WHERE kind = ?1")?;
            let mut rows = q.query(params![KIND_DM])?;
            while let Some(r) = rows.next()? {
                let log: Id32 = r.get(0)?;
                if !out.iter().any(|(l, _, dm, _, _)| *dm && *l == log) {
                    out.push((log, DM_CHANNEL, true, 0, 0));
                }
            }
        }
        let mut last = self.db.prepare(
            "SELECT m.author, p.name, m.ts, m.text, m.file_kind, m.gif, m.poll IS NOT NULL
             FROM messages m LEFT JOIN peers p ON p.id = m.author
             WHERE m.log = ?1 AND m.channel = ?2 AND m.thread IS NULL
             ORDER BY m.ts DESC, m.id DESC LIMIT 1",
        )?;
        let mut name = self
            .db
            .prepare("SELECT name FROM channels WHERE log = ?1 AND id = ?2")?;
        let mut views = Vec::with_capacity(out.len());
        for (log, channel, dm, unread, mentions) in out {
            let channel_name: Option<String> = if dm {
                None
            } else {
                name.query_row(params![log, channel], |r| r.get(0)).optional()?
            };
            let preview = last
                .query_row(params![log, channel], |r| {
                    let author: Id32 = r.get(0)?;
                    let name: Option<String> = r.get(1)?;
                    let gif = r.get::<_, Option<i64>>(5)? == Some(1);
                    let attachment = match r.get::<_, Option<i64>>(4)? {
                        Some(FILE_STICKER) => Some("sticker"),
                        Some(FILE_IMAGE) if gif => Some("gif"),
                        Some(FILE_IMAGE) => Some("image"),
                        Some(FILE_VIDEO) => Some("video"),
                        Some(_) => Some("file"),
                        None if r.get(6)? => Some("poll"),
                        None => None,
                    };
                    Ok(PreviewView {
                        mine: &author == me,
                        author_name: name.unwrap_or_else(|| fallback_name(&author)),
                        ts: r.get::<_, i64>(2)? as u64,
                        text: r.get(3)?,
                        attachment,
                    })
                })
                .optional()?;
            views.push(InboxView {
                chat: hex(&log),
                channel: (!dm).then(|| hex(&channel)),
                channel_name,
                unread,
                mentions,
                last: preview,
            });
        }
        Ok(views)
    }

    /// Si alguien está silenciado ahora en un servidor y, si tiene fin,
    /// hasta cuándo.
    pub fn silence(&self, log: &Id32, member: &Id32, now: u64) -> Result<(bool, Option<u64>)> {
        let until = silenced_until(&self.db, log, member, now)?;
        Ok((until.is_some(), until.filter(|u| *u < i64::MAX as u64)))
    }

    /// Si a alguien se le ha vetado en un servidor.
    pub fn is_banned(&self, log: &Id32, member: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT ban > 0 AND ban >= unban FROM member_times WHERE log = ?1 AND member = ?2",
                params![log, member],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Los vetados de un servidor, por nombre.
    pub fn bans(&self, log: &Id32) -> Result<Vec<BanView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT t.member, p.name, {avatar} FROM member_times t
             LEFT JOIN peers p ON p.id = t.member
             WHERE t.log = ?1 AND t.ban > 0 AND t.ban >= t.unban",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let avatar: Option<Id32> = r.get(2)?;
            Ok(BanView {
                name: name.unwrap_or_else(|| fallback_name(&id)),
                avatar: avatar.as_ref().map(|h| hex(h)),
                id: hex(&id),
            })
        })?;
        let mut out: Vec<BanView> = rows.collect::<rusqlite::Result<_>>()?;
        out.sort_by_key(|b| b.name.to_lowercase());
        Ok(out)
    }

    /// Si el dueño eliminó ese servidor.
    /// Si se eliminó o se escondió sin palabras: para entrar y para la
    /// pantalla es lo mismo.
    pub fn server_deleted(&self, log: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT deleted OR hidden != 0 FROM logs WHERE id = ?1", params![log], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .is_some_and(|d| d != 0))
    }

    pub fn servers(&self, me: &Id32, now: u64) -> Result<Vec<ServerView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT id, name, owner, {icon}, description,
                    EXISTS(SELECT 1 FROM meta WHERE key = 'muted:' || hex(logs.id)),
                    invites_closed,
                    EXISTS(SELECT 1 FROM meta WHERE key = 'notify_all:' || hex(logs.id)),
                    host, (SELECT name FROM peers WHERE id = logs.host)
             FROM logs WHERE kind = 1 AND gone = 0
                 AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(logs.id))
             ORDER BY created",
            icon = if_present("logs.icon")
        ))?;
        let rows = q.query_map([], |r| {
            let id: Id32 = r.get(0)?;
            let owner: Id32 = r.get(2)?;
            let icon: Option<Id32> = r.get(3)?;
            let is_owner = &owner == me;
            let is_admin = !is_owner && is_admin(&self.db, &id, me).unwrap_or(false);
            let invites_open = r.get::<_, i64>(6)? == 0;
            let host: Option<Id32> = r.get(8)?;
            let host_name: Option<String> = r.get(9)?;
            Ok(ServerView {
                id: hex(&id),
                name: r.get(1)?,
                is_owner,
                is_admin,
                owner: hex(&owner),
                icon: icon.as_ref().map(|h| hex(h)),
                description: r.get(4)?,
                muted: r.get(5)?,
                notify_all: r.get(7)?,
                invites_open,
                can_invite: invites_open || is_owner || is_admin,
                silenced: false,
                silenced_until: None,
                handle: String::new(),
                handle_clash: false,
                file_limit: DEFAULT_FILE_LIMIT,
                files_open: true,
                can_send_files: true,
                host: host.map(|host: [u8; 32]| HostView {
                    id: hex(&host),
                    name: host_name.unwrap_or_default(),
                    mine: false,
                    online: false,
                    raw: DeviceId(host),
                }),
                raw: id,
            })
        })?;
        let mut out: Vec<ServerView> = rows.collect::<rusqlite::Result<_>>()?;
        for server in &mut out {
            if self.host_of(&server.raw)?.is_none() {
                server.host = None;
            }
            if let Some(host) = &mut server.host {
                // A la vista va la persona, aunque aloje uno de sus equipos.
                if let Some(owner) = self.log_info(&server.raw)?.and_then(|i| i.owner)
                    && DeviceId::first_of(&owner) != host.raw
                {
                    host.id = hex(&owner);
                    host.name = self.peer_name(&owner)?;
                }
            }
            (server.silenced, server.silenced_until) = self.silence(&server.raw, me, now)?;
            server.file_limit = file_limit_at(&self.db, &server.raw, true, now)?;
            server.files_open = files_open_at(&self.db, &server.raw, now)?;
            server.can_send_files = server.files_open || server.is_owner || server.is_admin;
            if let Some(info) = self.server_handles(&server.raw)?.get(me) {
                server.handle = info.shown(me);
                server.handle_clash = info.clash;
            }
        }
        Ok(out)
    }

    /// No avisar de lo nuevo de un servidor: un ajuste solo mío.
    pub fn set_server_muted(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("muted:{}", hex(log).to_uppercase());
        self.set_setting(&key, on.then_some("1"))
    }

    /// Quitar un servidor de mi lista, o devolverlo: un ajuste solo mío. Al
    /// quitarlo se va también lo que tuviera a medio escribir en él.
    pub fn set_server_hidden(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("hidden:{}", hex(log).to_uppercase());
        let tx = self.db.unchecked_transaction()?;
        self.set_setting(&key, on.then_some("1"))?;
        if on {
            drop_drafts(&tx, log)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Servidores que he quitado de mi lista y en los que sigo.
    pub fn hidden_servers(
        &self,
        me: &Id32,
        device: &DeviceId,
    ) -> Result<Vec<crate::views::HiddenServerView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT id, name, owner, {icon}, host FROM logs
             WHERE kind = 1 AND gone = 0
                 AND EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(logs.id))
             ORDER BY created",
            icon = if_present("logs.icon")
        ))?;
        let rows = q.query_map([], |r| {
            Ok(crate::views::HiddenServerView {
                id: hex(&r.get::<_, Id32>(0)?),
                name: r.get(1)?,
                is_owner: &r.get::<_, Id32>(2)? == me,
                icon: r.get::<_, Option<Id32>>(3)?.map(|h| hex(&h)),
                hosted_here: r.get::<_, Option<Id32>>(4)?.as_ref() == Some(&device.0),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Todos los marcados, también aquellos de los que ya salí.
    pub fn hidden_marks(&self) -> Result<HashSet<String>> {
        let mut q = self
            .db
            .prepare("SELECT lower(substr(key, 8)) FROM meta WHERE key LIKE 'hidden:%'")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Avisar de cada mensaje de un servidor, no solo de las menciones.
    pub fn set_server_notify_all(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("notify_all:{}", hex(log).to_uppercase());
        self.set_setting(&key, on.then_some("1"))
    }

    /// Nombre de un servidor, también si ya no se enseña.
    pub fn server_name(&self, log: &Id32) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT name FROM logs WHERE id = ?1 AND kind = 1",
                params![log],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Si salí de ese servidor (y sigue guardado).
    pub fn left_server(&self, log: &Id32) -> Result<bool> {
        let gone: Option<i64> = self
            .db
            .query_row("SELECT gone FROM logs WHERE id = ?1", params![log], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(gone.is_some_and(|g| g != 0))
    }

    /// Cuántos canales de texto tiene un servidor.
    pub fn text_channels(&self, log: &Id32) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT COUNT(*) FROM channels WHERE log = ?1 AND kind = ?2 AND deleted = 0",
            params![log, CHANNEL_TEXT],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    pub fn channel_deleted(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted = 1",
                params![log, channel],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn has_channel(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted = 0",
                params![log, channel],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Huella de mi foto, si la tengo guardada.
    pub fn own_avatar_view(&self, me: &Id32) -> Result<Option<String>> {
        let avatar: Option<Option<Id32>> = self
            .db
            .query_row(
                &format!(
                    "SELECT {} FROM peers WHERE id = ?1",
                    if_present("peers.avatar")
                ),
                params![me],
                |r| r.get(0),
            )
            .optional()?;
        Ok(avatar.flatten().as_ref().map(|h| hex(h)))
    }

    pub fn channels(&self, log: &Id32) -> Result<Vec<ChannelView>> {
        let mut q = self
            .db
            .prepare(
                "SELECT id, name, kind, video FROM channels WHERE log = ?1 AND deleted = 0
                 ORDER BY pos IS NULL, pos, created, id",
            )?;
        let rows = q.query_map(params![log], |r| {
            let id: ChannelId = r.get(0)?;
            Ok(ChannelView {
                id: hex(&id),
                name: r.get(1)?,
                kind: match (r.get::<_, i64>(2)?, r.get::<_, bool>(3)?) {
                    (CHANNEL_VOICE, true) => "video",
                    (CHANNEL_VOICE, false) => "voice",
                    _ => "text",
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si es un canal de llamada: de voz o de vídeo.
    pub fn is_voice_channel(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND kind = ?3 AND deleted = 0",
                params![log, channel, CHANNEL_VOICE],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Un ajuste de texto guardado, como el micrófono elegido.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let value: Option<Vec<u8>> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(value.and_then(|v| String::from_utf8(v).ok()))
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.db.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value.as_bytes()],
            )?,
            None => self.db.execute("DELETE FROM meta WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    pub fn members(
        &self,
        log: &Id32,
        me: &Id32,
        now: u64,
        online: impl Fn(&Id32) -> bool,
    ) -> Result<Vec<MemberView>> {
        let owner = self.log_info(log)?.and_then(|i| i.owner);
        let mut q = self.db.prepare(&format!(
            "SELECT m.member, p.name, {avatar},
                        COALESCE(p.status, 0), COALESCE(p.status_text, '')
                 FROM members m LEFT JOIN peers p ON p.id = m.member
                 WHERE m.log = ?1",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let avatar: Option<Id32> = r.get(2)?;
            let (status, text): (u8, String) = (r.get(3)?, r.get(4)?);
            // Mi propio estado lo veo tal cual, también si soy invisible.
            let (online, status, status_text) = if &id == me {
                (true, status_name(status), text)
            } else {
                presence(online(&id), status, text)
            };
            Ok(MemberView {
                avatar: avatar.as_ref().map(|h| hex(h)),
                name: name.unwrap_or_else(|| fallback_name(&id)),
                online,
                status,
                status_text,
                is_owner: owner.as_ref() == Some(&id),
                is_admin: owner.as_ref() != Some(&id)
                    && is_admin(&self.db, log, &id).unwrap_or(false),
                is_me: &id == me,
                silenced: false,
                silenced_until: None,
                handle: String::new(),
                handle_clash: false,
                handle_fixed: false,
                activity: None,
                id: hex(&id),
                raw: id,
            })
        })?;
        let mut out: Vec<MemberView> = rows.collect::<rusqlite::Result<_>>()?;
        let handles = self.server_handles(log)?;
        for member in &mut out {
            (member.silenced, member.silenced_until) = self.silence(log, &member.raw, now)?;
            if let Some(info) = handles.get(&member.raw) {
                member.handle = info.shown(&member.raw);
                member.handle_clash = info.clash;
                member.handle_fixed = info.fixed;
            }
        }
        out.sort_by(|a, b| {
            (b.online, a.name.to_lowercase(), &a.id).cmp(&(a.online, b.name.to_lowercase(), &b.id))
        });
        Ok(out)
    }

    /// Los `limit` mensajes más recientes anteriores a `before`, del más
    /// antiguo al más nuevo.
    /// Enlaces enviados en un chat, del más reciente al más antiguo. Con
    /// `query`, solo los que tienen todas sus palabras en la dirección, el
    /// título, la descripción, el mensaje o el nombre de quien lo envió.
    pub fn links(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<LinkItem>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out: Vec<LinkItem> = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let mut q = self.db.prepare(
            "SELECT l.message, l.ts, l.url, l.title, l.description, l.site, l.image,
                    m.author, p.name, m.text
             FROM links l JOIN messages m ON m.id = l.message
             LEFT JOIN peers p ON p.id = m.author
             WHERE l.log = ?1 AND l.channel = ?2 AND l.ts < ?3
             ORDER BY l.ts DESC, l.message DESC, l.n",
        )?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before])?;
        while let Some(r) = rows.next()? {
            let ts = r.get::<_, i64>(1)? as u64;
            // La página no parte un instante: la siguiente pide «antes de».
            if out.len() >= limit as usize && out.last().is_some_and(|last| last.ts != ts) {
                break;
            }
            let (message, author): (Id32, Id32) = (r.get(0)?, r.get(7)?);
            let author_name = r
                .get::<_, Option<String>>(8)?
                .unwrap_or_else(|| fallback_name(&author));
            let text: String = r.get(9)?;
            let link = link_view(r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?);
            if !words.is_empty() {
                let all = fold(&format!(
                    "{}\n{}\n{}\n{}\n{text}\n{author_name}",
                    link.url, link.title, link.description, link.site
                ));
                if !words.iter().all(|w| all.contains(w)) {
                    continue;
                }
            }
            out.push(LinkItem {
                message: hex(&message),
                mine: &author == me,
                author: hex(&author),
                author_name,
                ts,
                text,
                link,
            });
        }
        Ok(out)
    }

    /// Las vistas previas que acompañan a un mensaje.
    fn previews(&self, message: &Id32) -> Result<Vec<LinkView>> {
        let mut q = self.db.prepare_cached(
            "SELECT url, title, description, site, image FROM links
             WHERE message = ?1 AND (title != '' OR image IS NOT NULL) ORDER BY n",
        )?;
        let rows = q.query_map(params![message], |r| {
            Ok(link_view(
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn messages(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts < ?3
             AND m.thread IS NULL ORDER BY m.ts DESC, m.id DESC LIMIT ?4"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let rows = q.query_map(params![log, channel, before, limit], message_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        out.reverse();
        Ok(out)
    }

    /// Mensajes del chat que contienen todas las palabras de `query`, en el
    /// texto o en el nombre del archivo adjunto, del más reciente al más
    /// antiguo. No distingue mayúsculas ni acentos.
    pub fn search(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out = Vec::new();
        if words.is_empty() || limit == 0 {
            return Ok(out);
        }
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts < ?3
             ORDER BY m.ts DESC, m.id DESC"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before])?;
        while let Some(r) = rows.next()? {
            let row = message_row(r)?;
            let mut text = fold(&row.text);
            if let Some(file) = row
                .file
                .as_deref()
                .and_then(|raw| postcard::from_bytes::<FileRef>(raw).ok())
            {
                text.push('\n');
                text.push_str(&fold(&file.name));
            }
            if words.iter().all(|w| text.contains(w)) {
                out.push(self.finish_view(row, me)?);
                if out.len() >= limit as usize {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Mensajes del chat con un adjunto de tipo `kind` (`image`, `video` o
    /// `file`), del más reciente al más antiguo. Con `query`, solo los que
    /// tienen todas sus palabras en el nombre del archivo, el texto que lo
    /// acompaña o el nombre de quien lo envió.
    pub fn media(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        kind: &str,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let code = match kind {
            "image" => FILE_IMAGE,
            "video" => FILE_VIDEO,
            _ => FILE_OTHER,
        };
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.file_kind = ?4
             AND m.ts < ?3 ORDER BY m.ts DESC, m.id DESC"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before, code])?;
        while let Some(r) = rows.next()? {
            let row = message_row(r)?;
            let Some(file) = row
                .file
                .as_deref()
                .and_then(|raw| postcard::from_bytes::<FileRef>(raw).ok())
            else {
                continue;
            };
            if !words.is_empty() {
                let author = row
                    .name
                    .clone()
                    .unwrap_or_else(|| fallback_name(&row.author));
                let text = fold(&format!("{}\n{}\n{author}", file.name, row.text));
                if !words.iter().all(|w| text.contains(w)) {
                    continue;
                }
            }
            out.push(self.finish_view(row, me)?);
            if out.len() >= limit as usize {
                break;
            }
        }
        Ok(out)
    }

    /// Cuántos adjuntos de cada tipo hay en un chat.
    pub fn media_counts(&self, log: &Id32, channel: &ChannelId) -> Result<MediaCounts> {
        let mut q = self.db.prepare(
            "SELECT file_kind, COUNT(*) FROM messages
             WHERE log = ?1 AND channel = ?2 AND file_kind IS NOT NULL GROUP BY file_kind",
        )?;
        let mut rows = q.query(params![log, channel])?;
        let mut counts = MediaCounts::default();
        while let Some(r) = rows.next()? {
            let n = r.get::<_, i64>(1)? as u32;
            match r.get::<_, i64>(0)? {
                FILE_IMAGE => counts.images = n,
                FILE_VIDEO => counts.videos = n,
                FILE_STICKER => {}
                _ => counts.files += n,
            }
        }
        counts.links = self.db.query_row(
            "SELECT COUNT(*) FROM links WHERE log = ?1 AND channel = ?2",
            params![log, channel],
            |r| r.get::<_, i64>(0),
        )? as u32;
        Ok(counts)
    }

    /// El mensaje `id`, los `context` anteriores y todos los posteriores, del
    /// más antiguo al más nuevo: lo que hace falta para saltar a él.
    pub fn messages_from(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        id: &Id32,
        context: u32,
    ) -> Result<Vec<MessageView>> {
        // De un mensaje de dentro de una conversación se va al que la abre.
        let ts: i64 = self
            .db
            .query_row(
                "SELECT ts FROM messages WHERE log = ?1 AND channel = ?2
                 AND id = COALESCE((SELECT thread FROM messages WHERE id = ?3), ?3)",
                params![log, channel, id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        let mut out = self.messages(log, channel, me, Some(ts as u64), context)?;
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts >= ?3
             AND m.thread IS NULL ORDER BY m.ts, m.id"
        ))?;
        let rows = q.query_map(params![log, channel, ts], message_row)?;
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        Ok(out)
    }

    /// Artefactos activados en un canal.
    pub fn artifacts(&self, log: &Id32, channel: &ChannelId) -> Result<Vec<String>> {
        let mut q = self
            .db
            .prepare("SELECT kind FROM artifacts WHERE log = ?1 AND channel = ?2 ORDER BY kind")?;
        let rows = q.query_map(params![log, channel], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ── Contenidos reservados ───────────────────────────────────────────

    /// Crea la clave de un contenido para `members` y la guarda.
    pub fn new_secret(&mut self, log: &Id32, members: &[Id32]) -> Result<Key> {
        let key: Key = crypto::random();
        let id = epoch_id(&key);
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO secrets(log, id, key) VALUES(?1, ?2, ?3)",
            params![log, id, key],
        )?;
        for member in members {
            tx.execute(
                "INSERT OR IGNORE INTO secret_members(log, secret, member) VALUES(?1, ?2, ?3)",
                params![log, id, member],
            )?;
        }
        tx.commit()?;
        Ok(key)
    }

    pub fn private_key(&self, log: &Id32, id: &EpochId) -> Result<Option<Key>> {
        Ok(self
            .db
            .query_row(
                "SELECT key FROM secrets WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// De las claves pedidas, las que tengo y son para `peer`.
    pub fn secrets_for(&self, log: &Id32, ids: &[EpochId], peer: &Id32) -> Result<Vec<Key>> {
        let mut out = Vec::new();
        for id in ids {
            let key: Option<Key> = self
                .db
                .query_row(
                    "SELECT s.key FROM secrets s JOIN secret_members m
                         ON m.log = s.log AND m.secret = s.id
                     WHERE s.log = ?1 AND s.id = ?2 AND m.member = ?3",
                    params![log, id, peer],
                    |r| r.get(0),
                )
                .optional()?;
            out.extend(key);
        }
        Ok(out)
    }

    /// Claves de contenidos reservados de `log` que tengo guardados sin
    /// poder leer.
    pub fn wanted_secrets(&self, log: &Id32) -> Result<Vec<EpochId>> {
        let mut q = self
            .db
            .prepare("SELECT DISTINCT secret FROM private_waiting WHERE log = ?1 LIMIT 256")?;
        let rows = q.query_map(params![log], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Guarda la clave de un contenido reservado y aplica lo que la estaba
    /// esperando. Devuelve los eventos que tuvieron efecto.
    pub fn add_secret(&mut self, log: &Id32, key: &Key, now: u64) -> Result<Vec<Id32>> {
        let secret = epoch_id(key);
        let tx = self.db.transaction()?;
        let Some(info) = log_info(&tx, log)? else {
            return Ok(Vec::new());
        };
        tx.execute(
            "INSERT OR IGNORE INTO secrets(log, id, key) VALUES(?1, ?2, ?3)",
            params![log, secret, key],
        )?;
        let waiting: Vec<Id32> = {
            let mut q =
                tx.prepare("SELECT event FROM private_waiting WHERE log = ?1 AND secret = ?2")?;
            q.query_map(params![log, secret], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for event in waiting {
            let body: Option<Vec<u8>> = tx
                .query_row("SELECT body FROM events WHERE id = ?1", params![event], |r| {
                    r.get(0)
                })
                .optional()?;
            let mut keep = false;
            if let Some(b) = body.as_deref().and_then(decode_body) {
                let content = match &b.payload {
                    Payload::Sealed { epoch, data } => match epoch_key(&tx, log, epoch)? {
                        Some(k) => open_payload(&k, &b.log, &b.author, b.seq, data),
                        None => None,
                    },
                    other => Some(other.clone()),
                };
                if let Some(Payload::Private { secret: s, data }) = &content
                    && *s == secret
                {
                    let _ = data;
                    // Se aplica como lo demás (con su hora firmada y su
                    // destino), para que al rehacerlo no se pierda.
                    match content::retouch(&tx, &event, info.is_server, now)? {
                        Some(Outcome::Applied) => out.push(event),
                        // Falta el canal o aún no es su hora: sigue esperando.
                        Some(Outcome::NotReady | Outcome::TooBig) => keep = true,
                        _ => {}
                    }
                }
            }
            if !keep {
                tx.execute(
                    "DELETE FROM private_waiting WHERE log = ?1 AND event = ?2",
                    params![log, event],
                )?;
            }
        }
        tx.commit()?;
        Ok(out)
    }

    // ── Calendario ──────────────────────────────────────────────────────

    /// Los eventos del calendario de un canal que puedo ver, por fecha.
    pub fn calendar(&self, log: &Id32, channel: &ChannelId) -> Result<Vec<CalendarEventView>> {
        let ids: Vec<Id32> = {
            let mut q = self.db.prepare(
                "SELECT id FROM calendar WHERE log = ?1 AND channel = ?2 ORDER BY starts, id",
            )?;
            q.query_map(params![log, channel], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for id in ids {
            let Some(info) = self.calendar_event(log, &id)? else {
                continue;
            };
            let mut audience = Vec::new();
            for member in info.audience.iter().filter(|m| **m != info.author) {
                audience.push(CalendarPersonView {
                    id: hex(member),
                    name: self.peer_name(member)?,
                });
            }
            out.push(CalendarEventView {
                id: hex(&info.id),
                title: info.title,
                note: info.note,
                start: info.start,
                end: info.end,
                all_day: info.all_day,
                color: info.color,
                private: info.secret.is_some(),
                audience,
            });
        }
        Ok(out)
    }

    /// Un evento del calendario, por su identificador.
    pub fn calendar_event(&self, log: &Id32, id: &Id32) -> Result<Option<CalendarInfo>> {
        self.calendar_where("id", log, id)
    }

    /// El evento del calendario que creó el evento `event` del registro.
    pub fn calendar_created_by(&self, log: &Id32, event: &Id32) -> Result<Option<CalendarInfo>> {
        self.calendar_where("first", log, event)
    }

    fn calendar_where(&self, column: &str, log: &Id32, value: &Id32) -> Result<Option<CalendarInfo>> {
        let info = self
            .db
            .query_row(
                &format!(
                    "SELECT id, channel, author, title, note, starts, ends, all_day, color, secret
                     FROM calendar WHERE log = ?1 AND {column} = ?2"
                ),
                params![log, value],
                |r| {
                    Ok(CalendarInfo {
                        id: r.get(0)?,
                        channel: r.get(1)?,
                        author: r.get(2)?,
                        title: r.get(3)?,
                        note: r.get(4)?,
                        start: r.get::<_, i64>(5)? as u64,
                        end: r.get::<_, i64>(6)? as u64,
                        all_day: r.get(7)?,
                        color: r.get(8)?,
                        secret: r.get(9)?,
                        audience: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut info) = info else {
            return Ok(None);
        };
        if let Some(secret) = &info.secret {
            let mut q = self.db.prepare(
                "SELECT member FROM secret_members WHERE log = ?1 AND secret = ?2 ORDER BY member",
            )?;
            info.audience = q
                .query_map(params![log, secret], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(Some(info))
    }

    /// Los artículos de la wiki de un canal, por título. Con `query`, solo
    /// los que contienen todas sus palabras, primero los que las llevan en
    /// el título. Sin el texto entero: cada uno trae un extracto.
    pub fn wiki(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
    ) -> Result<Vec<WikiArticleView>> {
        let ids: Vec<Id32> = {
            let mut q = self
                .db
                .prepare("SELECT id FROM wiki WHERE log = ?1 AND channel = ?2")?;
            q.query_map(params![log, channel], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let terms: Vec<String> = fold(query).split_whitespace().map(String::from).collect();
        let mut found: Vec<(bool, String, WikiArticleView)> = Vec::new();
        for id in ids {
            let Some(mut view) = self.wiki_article(log, &id, me)? else {
                continue;
            };
            let (title, body) = (fold(&view.title), fold(&view.body));
            if !terms.iter().all(|t| title.contains(t) || body.contains(t)) {
                continue;
            }
            let in_title = !terms.is_empty() && terms.iter().all(|t| title.contains(t));
            view.excerpt = wiki_excerpt(&view.body, terms.first().map(String::as_str));
            view.body = String::new();
            found.push((!in_title, title, view));
        }
        found.sort_by(|a, b| (a.0, &a.1, &a.2.id).cmp(&(b.0, &b.1, &b.2.id)));
        Ok(found.into_iter().map(|(_, _, view)| view).collect())
    }

    /// Un artículo de la wiki con su texto entero y cómo va su validación.
    pub fn wiki_article(&self, log: &Id32, id: &Id32, me: &Id32) -> Result<Option<WikiArticleView>> {
        let Some(info) = self.wiki_info(log, id)? else {
            return Ok(None);
        };
        let created: i64 =
            self.db
                .query_row("SELECT ts FROM wiki WHERE id = ?1", params![id], |r| r.get(0))?;
        // Cuentan los votos de quienes siguen en el servidor, dados a esta
        // redacción; el de quien lo escribió, no.
        let (up, down, my_vote): (u32, u32, i8) = self.db.query_row(
            "SELECT COALESCE(SUM(v.vote = 1), 0), COALESCE(SUM(v.vote = -1), 0),
                    COALESCE(SUM(CASE WHEN v.author = ?5 THEN v.vote ELSE 0 END), 0)
             FROM wiki_votes v
             WHERE v.article = ?1 AND v.log = ?2 AND v.rev = ?3 AND v.author != ?4
               AND EXISTS(SELECT 1 FROM members m WHERE m.log = v.log AND m.member = v.author)",
            params![id, log, info.edited as i64, info.author, me],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let members: u32 = self.db.query_row(
            "SELECT COUNT(*) FROM members WHERE log = ?1",
            params![log],
            |r| r.get(0),
        )?;
        let need = wiki_votes_needed(members);
        let status = if up >= down + need {
            "validated"
        } else if down >= up + need {
            "false"
        } else {
            "unverified"
        };
        let owner = self.log_info(log)?.and_then(|i| i.owner);
        Ok(Some(WikiArticleView {
            thread: self.thread_view(log, &info.channel, id, me)?,
            id: hex(id),
            kind: if info.skill { "skill" } else { "article" },
            excerpt: String::new(),
            author_name: self.peer_name(&info.author)?,
            mine: &info.author == me,
            can_delete: &info.author == me || owner.as_ref() == Some(me) || self.is_admin(log, me)?,
            author: hex(&info.author),
            title: info.title,
            body: info.body,
            created: created as u64,
            edited: info.edited,
            status: status.to_string(),
            up,
            down,
            need,
            my_vote,
        }))
    }

    /// Lo que hace falta saber de un artículo para actuar sobre él.
    pub fn wiki_info(&self, log: &Id32, id: &Id32) -> Result<Option<WikiInfo>> {
        Ok(self
            .db
            .query_row(
                "SELECT channel, author, title, lead || body || trail, edited, skill
                 FROM wiki WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| {
                    Ok(WikiInfo {
                        channel: r.get(0)?,
                        author: r.get(1)?,
                        title: r.get(2)?,
                        body: r.get(3)?,
                        edited: r.get::<_, i64>(4)? as u64,
                        skill: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Las tareas de la lista de un canal, por orden de creación.
    pub fn tasks(&self, log: &Id32, channel: &ChannelId, me: &Id32) -> Result<Vec<TaskView>> {
        let rows: Vec<(Id32, String, String, Id32, Id32, Option<String>, i64)> = {
            let mut q = self.db.prepare(
                "SELECT k.id, k.title, k.note, k.author, k.assignee,
                        (SELECT name FROM peers WHERE id = k.assignee), k.ts
                 FROM tasks k WHERE k.log = ?1 AND k.channel = ?2 ORDER BY k.ts, k.id",
            )?;
            q.query_map(params![log, channel], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for (id, title, note, author, assignee, name, ts) in rows {
            let mark = self.task_mark(&id, &author, &assignee)?;
            out.push(TaskView {
                thread: self.thread_view(log, channel, &id, me)?,
                id: hex(&id),
                title,
                note,
                assignee_name: name.unwrap_or_else(|| fallback_name(&assignee)),
                mine: &assignee == me,
                assignee: hex(&assignee),
                done: mark.is_some_and(|(_, done, _)| done),
                done_at: mark.filter(|(_, done, _)| *done).map(|(_, _, at)| at),
                created: ts as u64,
            });
        }
        Ok(out)
    }

    /// Lo último que se dijo de si una tarea está hecha, entre quien la
    /// creó y quien la tiene asignada: quién, qué y cuándo.
    fn task_mark(
        &self,
        task: &Id32,
        author: &Id32,
        assignee: &Id32,
    ) -> Result<Option<(Id32, bool, u64)>> {
        Ok(self
            .db
            .query_row(
                "SELECT author, done, ts FROM task_marks
                 WHERE task = ?1 AND author IN (?2, ?3) ORDER BY ts DESC, author DESC LIMIT 1",
                params![task, author, assignee],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)),
            )
            .optional()?)
    }

    /// Lo que hace falta saber de una tarea para actuar sobre ella.
    pub fn task_info(&self, log: &Id32, id: &Id32) -> Result<Option<TaskInfo>> {
        let found = self
            .db
            .query_row(
                "SELECT channel, author, assignee, title, note FROM tasks
                 WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| {
                    Ok((
                        r.get::<_, ChannelId>(0)?,
                        r.get::<_, Id32>(1)?,
                        r.get::<_, Id32>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((channel, author, assignee, title, note)) = found else {
            return Ok(None);
        };
        let mark = self.task_mark(id, &author, &assignee)?;
        Ok(Some(TaskInfo {
            channel,
            author,
            assignee,
            title,
            note,
            done: mark.is_some_and(|(_, done, _)| done),
            marked_by: mark.map(|(who, _, _)| who),
        }))
    }

    /// Cómo se llama alguien aquí.
    pub fn peer_name(&self, id: &Id32) -> Result<String> {
        let name: Option<String> = self
            .db
            .query_row("SELECT name FROM peers WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten();
        Ok(name.unwrap_or_else(|| fallback_name(id)))
    }

    /// Elementos del tablero de un canal. Con `only`, esos en concreto,
    /// incluidos los eliminados; sin él, todos los que siguen puestos.
    pub fn board(
        &self,
        log: &Id32,
        channel: &ChannelId,
        only: Option<&[BoardItemId]>,
    ) -> Result<Vec<BoardItemView>> {
        let view = |r: &rusqlite::Row| {
            Ok(BoardItemView {
                id: hex(&r.get::<_, BoardItemId>(0)?),
                data: r.get(1)?,
                deleted: r.get::<_, i64>(2)? != 0,
            })
        };
        let mut out = Vec::new();
        match only {
            None => {
                let mut q = self.db.prepare(
                    "SELECT id, data, deleted FROM board
                     WHERE log = ?1 AND channel = ?2 AND deleted = 0 ORDER BY ts, id",
                )?;
                for row in q.query_map(params![log, channel], view)? {
                    out.push(row?);
                }
            }
            Some(ids) => {
                let mut q = self.db.prepare(
                    "SELECT id, data, deleted FROM board
                     WHERE log = ?1 AND channel = ?2 AND id = ?3",
                )?;
                for id in ids {
                    if let Some(item) = q.query_row(params![log, channel, id], view).optional()? {
                        out.push(item);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Resumen de la conversación que cuelga de `root`, si tiene mensajes.
    fn thread_view(
        &self,
        log: &Id32,
        channel: &ChannelId,
        root: &Id32,
        me: &Id32,
    ) -> Result<Option<ThreadView>> {
        let mut q = self.db.prepare_cached(
            "SELECT COUNT(*), COALESCE(MAX(m.ts), 0),
                    COALESCE(SUM(m.author != ?4 AND e.n > COALESCE(
                        (SELECT n FROM thread_reads r WHERE r.log = ?1 AND r.root = ?3), 0)), 0),
                    COALESCE(SUM(m.author = ?4), 0)
                        + EXISTS(SELECT 1 FROM messages o WHERE o.id = ?3 AND o.author = ?4)
                        + EXISTS(SELECT 1 FROM tasks k WHERE k.id = ?3
                                 AND (k.author = ?4 OR k.assignee = ?4))
                        + EXISTS(SELECT 1 FROM wiki w WHERE w.id = ?3 AND w.author = ?4)
             FROM messages m JOIN events e ON e.id = m.id
             WHERE m.thread = ?3 AND m.log = ?1 AND m.channel = ?2",
        )?;
        let view = q.query_row(params![log, channel, root, me], |r| {
            Ok(ThreadView {
                count: r.get(0)?,
                last: r.get::<_, i64>(1)? as u64,
                unread: r.get(2)?,
                involved: r.get::<_, i64>(3)? > 0,
            })
        })?;
        Ok((view.count > 0).then_some(view))
    }

    /// Los mensajes de la conversación que cuelga de `root`, por orden.
    pub fn thread_messages(&self, log: &Id32, root: &Id32, me: &Id32) -> Result<Vec<MessageView>> {
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.thread = ?2
             AND m.channel = COALESCE(
                 (SELECT channel FROM messages WHERE id = ?2 AND thread IS NULL),
                 (SELECT channel FROM tasks WHERE id = ?2),
                 (SELECT channel FROM wiki WHERE id = ?2))
             ORDER BY m.ts, m.id"
        ))?;
        let rows = q.query_map(params![log, root], message_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        Ok(out)
    }

    /// Da por leída la conversación de un mensaje hasta ahora.
    pub fn mark_thread_read(&self, log: &Id32, root: &Id32) -> Result<()> {
        self.db.execute(
            "INSERT INTO thread_reads(log, root, n)
             VALUES(?1, ?2, (SELECT COALESCE(MAX(n), 0) FROM events))
             ON CONFLICT(log, root) DO UPDATE SET n = excluded.n",
            params![log, root],
        )?;
        Ok(())
    }

    /// De qué mensaje cuelga otro, si va dentro de una conversación.
    pub fn thread_root(&self, log: &Id32, id: &Id32) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row(
                "SELECT thread FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Un mensaje concreto de un registro, si existe.
    pub fn message_view(&self, log: &Id32, id: &Id32, me: &Id32) -> Result<Option<MessageView>> {
        let row = self
            .db
            .query_row(
                &format!("{MESSAGE_SELECT} WHERE m.log = ?1 AND m.id = ?2"),
                params![log, id],
                message_row,
            )
            .optional()?;
        row.map(|r| self.finish_view(r, me)).transpose()
    }

    pub fn message_author(&self, log: &Id32, id: &Id32) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row(
                "SELECT author FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn has_reacted(&self, id: &Id32, author: &Id32, emoji: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM reactions WHERE message = ?1 AND author = ?2 AND emoji = ?3",
                params![id, author, emoji],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Completa un mensaje con la cita y las reacciones.
    /// Una encuesta con el recuento de sus votos. De cada persona vale su
    /// último voto; si la encuesta está cerrada, solo los anteriores al
    /// cierre, para que todos cuenten lo mismo llegue en el orden que llegue.
    fn poll_view(
        &self,
        log: &Id32,
        message: &Id32,
        def: PollDef,
        closed: Option<u64>,
        me: &Id32,
    ) -> Result<PollView> {
        let mut options: Vec<PollOptionView> = def
            .options
            .into_iter()
            .map(|text| PollOptionView {
                text,
                votes: 0,
                mine: false,
                voters: Vec::new(),
            })
            .collect();
        let mut q = self.db.prepare(
            "SELECT v.author, p.name, v.options FROM poll_votes v
             LEFT JOIN peers p ON p.id = v.author
             WHERE v.message = ?1 AND v.log = ?2 AND v.ts <= ?3
             ORDER BY v.ts, v.author",
        )?;
        let limit = closed.map(|t| t as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![message, log, limit])?;
        let mut voters = 0;
        while let Some(r) = rows.next()? {
            let author: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let chosen: Vec<u8> = r.get(2)?;
            let mut chosen: Vec<usize> = chosen
                .into_iter()
                .map(usize::from)
                .filter(|i| *i < options.len())
                .collect();
            chosen.dedup();
            if !def.multiple {
                chosen.truncate(1);
            }
            if chosen.is_empty() {
                continue;
            }
            voters += 1;
            let name = name.unwrap_or_else(|| fallback_name(&author));
            for i in chosen {
                options[i].votes += 1;
                options[i].mine |= &author == me;
                options[i].voters.push(name.clone());
            }
        }
        Ok(PollView {
            options,
            multiple: def.multiple,
            closed: closed.is_some(),
            voters,
        })
    }

    /// Si un mensaje es una encuesta: si admite varias opciones, cuántas
    /// tiene y si está cerrada.
    pub fn poll_info(&self, log: &Id32, id: &Id32) -> Result<Option<(bool, usize, bool)>> {
        let row: Option<(Option<Vec<u8>>, Option<i64>)> = self
            .db
            .query_row(
                "SELECT poll, poll_closed FROM messages WHERE id = ?1 AND log = ?2",
                params![id, log],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, closed)| {
            let def = postcard::from_bytes::<PollDef>(&raw?).ok()?;
            Some((def.multiple, def.options.len(), closed.is_some()))
        }))
    }

    fn finish_view(&self, row: MessageRow, me: &Id32) -> Result<MessageView> {
        let reply_to = match &row.reply_to {
            None => None,
            Some(target) => {
                let quoted: Option<(Id32, Option<String>, String)> = self
                    .db
                    .query_row(
                        "SELECT m.author, p.name, m.text, m.file, m.file_kind
                         FROM messages m LEFT JOIN peers p ON p.id = m.author
                         WHERE m.log = ?1 AND m.id = ?2",
                        params![row.log, target],
                        |r| {
                            let text: String = r.get(2)?;
                            let file: Option<Vec<u8>> = r.get(3)?;
                            // De un adjunto sin texto se cita su nombre.
                            let text = match file {
                                Some(_) if r.get::<_, Option<i64>>(4)? == Some(FILE_STICKER) => {
                                    "Sticker".to_string()
                                }
                                Some(raw) if text.is_empty() => {
                                    postcard::from_bytes::<FileRef>(&raw)
                                        .map(|f| f.name)
                                        .unwrap_or_default()
                                }
                                _ => text,
                            };
                            Ok((r.get(0)?, r.get(1)?, text))
                        },
                    )
                    .optional()?;
                Some(match quoted {
                    Some((author, name, text)) => ReplyView {
                        id: hex(target),
                        author_name: name.unwrap_or_else(|| fallback_name(&author)),
                        text: text.chars().take(QUOTE_CHARS).collect(),
                        missing: false,
                    },
                    None => ReplyView {
                        id: hex(target),
                        author_name: String::new(),
                        text: String::new(),
                        missing: true,
                    },
                })
            }
        };
        let mut q = self.db.prepare(
            "SELECT emoji, COUNT(*), SUM(author = ?2) FROM reactions
             WHERE message = ?1 AND log = ?3 GROUP BY emoji ORDER BY MIN(n)",
        )?;
        let reactions = q
            .query_map(params![row.id, me, row.log], |r| {
                Ok(ReactionView {
                    emoji: r.get(0)?,
                    count: r.get::<_, i64>(1)? as u32,
                    mine: r.get::<_, i64>(2)? > 0,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let poll = match row
            .poll
            .as_deref()
            .and_then(|raw| postcard::from_bytes::<PollDef>(raw).ok())
        {
            Some(def) => Some(self.poll_view(&row.log, &row.id, def, row.poll_closed, me)?),
            None => None,
        };
        let units = row.text.encode_utf16().count() as u32;
        let mentions: Vec<MentionView> = {
            let mut q = self.db.prepare_cached(
                "SELECT start, len, who FROM mentions WHERE message = ?1 ORDER BY start",
            )?;
            q.query_map(params![row.id], |r| {
                let who: Vec<u8> = r.get(2)?;
                Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, who))
            })?
            .filter_map(|m| match m {
                // Un tramo que no cabe en el texto no se enseña.
                Ok((start, len, _)) if start + len > units => None,
                Ok((start, len, who)) => Some(Ok(MentionView {
                    start,
                    len,
                    me: who.is_empty() || who == me,
                    id: (!who.is_empty()).then(|| hex(&who)),
                })),
                Err(e) => Some(Err(e)),
            })
            .collect::<rusqlite::Result<_>>()?
        };
        let thread = self.thread_view(
            &row.log,
            &row.channel,
            row.thread.as_ref().unwrap_or(&row.id),
            me,
        )?;
        Ok(MessageView {
            thread,
            thread_root: row.thread.as_ref().map(|id| hex(id)),
            poll,
            mentions_me: &row.author != me && mentions.iter().any(|m| m.me),
            mentions,
            links: self.previews(&row.id)?,
            sticker: row
                .pack
                .and_then(|raw| postcard::from_bytes::<PackRef>(&raw).ok())
                .map(|p| StickerRefView {
                    pack: hex(&p.id),
                    pack_name: p.name,
                }),
            id: hex(&row.id),
            author_name: row.name.unwrap_or_else(|| fallback_name(&row.author)),
            mine: &row.author == me,
            author: hex(&row.author),
            ts: row.ts,
            text: row.text,
            edited: row.edited,
            reply_to,
            reactions,
            file: match row
                .file
                .and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok())
            {
                Some(f) => {
                    let trusted = self.trusts_images(&row.log, &row.author, me, now_ms())?;
                    Some(self.file_view(f, trusted))
                }
                None => None,
            },
        })
    }
}

/// Longitud máxima del texto citado que se muestra en una respuesta.
const QUOTE_CHARS: usize = 140;

const MESSAGE_SELECT: &str =
    "SELECT m.id, m.log, m.author, p.name, m.ts, m.text, m.edited, m.reply_to, m.file,
            m.pack, m.poll, m.poll_closed, m.thread, m.channel
     FROM messages m LEFT JOIN peers p ON p.id = m.author";

/// Lo que se guarda de una encuesta junto a su mensaje; la pregunta es el
/// texto del mensaje.
#[derive(serde::Serialize, serde::Deserialize)]
struct PollDef {
    options: Vec<String>,
    multiple: bool,
}

/// Marca de que los enlaces de los mensajes ya guardados están recogidos.
const LINKS_INDEXED: &str = "links_indexed_2";
/// Marca de que lo que había antes de guardar lo leído ya se dio por leído.
const READS_STARTED: &str = "reads_started";
/// Marca de que los adjuntos de los mensajes ya guardados están en
/// `kept_files`.
const FILES_KEPT: &str = "files_kept";

fn link_view(
    url: String,
    title: String,
    description: String,
    site: String,
    image: Option<Vec<u8>>,
) -> LinkView {
    LinkView {
        host: links::host(&url),
        url,
        title,
        description,
        site,
        image: image.and_then(|raw| {
            thumb_mime(&raw).map(|mime| format!("data:{mime};base64,{}", BASE64.encode(&raw)))
        }),
    }
}

/// Apunta los enlaces que hay en el texto de un mensaje. Si el mensaje ya
/// tenía (se editó), los que siguen conservan su vista previa.
fn set_links(
    db: &Connection,
    message: &Id32,
    log: &Id32,
    channel: &ChannelId,
    ts: i64,
    text: &str,
) -> Result<()> {
    type Kept = (String, String, String, String, Option<Vec<u8>>);
    let kept: Vec<Kept> = {
        let mut q = db.prepare_cached(
            "SELECT url, title, description, site, image FROM links WHERE message = ?1",
        )?;
        let rows = q.query_map(params![message], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if !kept.is_empty() {
        db.execute("DELETE FROM links WHERE message = ?1", params![message])?;
    }
    if !text.contains('.') {
        return Ok(());
    }
    let mut put = db.prepare_cached(
        "INSERT INTO links(message, n, log, channel, ts, url, title, description, site, image)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (n, url) in links::extract(text).into_iter().enumerate() {
        let old = kept.iter().find(|k| k.0 == url);
        put.execute(params![
            message,
            n as i64,
            log,
            channel,
            ts,
            url,
            old.map_or("", |k| k.1.as_str()),
            old.map_or("", |k| k.2.as_str()),
            old.map_or("", |k| k.3.as_str()),
            old.and_then(|k| k.4.as_deref()),
        ])?;
    }
    Ok(())
}

/// Tipo de adjunto de un mensaje, como se guarda en `file_kind`.
const FILE_IMAGE: i64 = 0;
const FILE_VIDEO: i64 = 1;
const FILE_OTHER: i64 = 2;
/// Un sticker: no cuenta como multimedia del chat.
const FILE_STICKER: i64 = 3;

fn file_kind(file: &FileRef) -> i64 {
    match file.kind() {
        "image" => FILE_IMAGE,
        "video" => FILE_VIDEO,
        _ => FILE_OTHER,
    }
}

const CHANNEL_TEXT: i64 = 0;
const CHANNEL_VOICE: i64 = 1;

struct MessageRow {
    id: Id32,
    log: Id32,
    author: Id32,
    name: Option<String>,
    ts: u64,
    text: String,
    edited: bool,
    reply_to: Option<Id32>,
    file: Option<Vec<u8>>,
    pack: Option<Vec<u8>>,
    poll: Option<Vec<u8>>,
    poll_closed: Option<u64>,
    thread: Option<Id32>,
    channel: ChannelId,
}

fn message_row(r: &rusqlite::Row) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: r.get(0)?,
        log: r.get(1)?,
        author: r.get(2)?,
        name: r.get(3)?,
        ts: r.get::<_, i64>(4)? as u64,
        text: r.get(5)?,
        edited: r.get::<_, i64>(6)? != 0,
        reply_to: r.get(7)?,
        file: r.get(8)?,
        pack: r.get(9)?,
        poll: r.get(10)?,
        poll_closed: r.get::<_, Option<i64>>(11)?.map(|t| t as u64),
        thread: r.get(12)?,
        channel: r.get(13)?,
    })
}

/// Un trozo corto de un artículo para las listas: donde aparece `term` (ya
/// en minúsculas y sin acentos) o, si no, el comienzo. Sin marcas de formato.
fn wiki_excerpt(body: &str, term: Option<&str>) -> String {
    const LEN: usize = 180;
    // Cada línea sin lo que la hace título, cita o elemento de una lista.
    let plain: Vec<char> = body
        .lines()
        // La raya que separa la cabecera de una tabla no dice nada.
        .filter(|line| !line.contains("---") || line.contains(char::is_alphanumeric))
        .map(|line| {
            let line = line.trim().trim_start_matches(['#', '>', '-', '*', '•']);
            let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
            let line = match numbered.strip_prefix(['.', ')']) {
                Some(rest) if numbered.len() < line.len() => rest,
                _ => line,
            };
            // La casilla de una lista de tareas.
            let line = line.trim_start();
            let line = ["[ ]", "[x]", "[X]"]
                .iter()
                .find_map(|mark| line.strip_prefix(mark))
                .unwrap_or(line);
            // Las marcas de color, tamaño o alineación, como `{c=#f07178}`.
            let mut text = String::with_capacity(line.len());
            let mut rest = line;
            while let Some(open) = rest.find('{') {
                let close = rest[open..].find('}').filter(|len| *len <= 40);
                match close {
                    Some(len) if !rest[..open].ends_with('\\') => {
                        text.push_str(&rest[..open]);
                        rest = &rest[open + len + 1..];
                    }
                    _ => {
                        text.push_str(&rest[..=open]);
                        rest = &rest[open + 1..];
                    }
                }
            }
            text.push_str(rest);
            // Una nota al pie queda como un inciso.
            text.replace("^[", " ")
                .replace(['*', '`', '[', ']', '\\', '{', '}'], "")
                .replace('|', " ")
                .replace("~~", "")
                .replace("==", "")
                .replace("__", "")
        })
        .flat_map(|line| line.split_whitespace().map(String::from).collect::<Vec<_>>())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    // Dónde empieza cada letra original en el texto ya plegado.
    let mut folded = String::new();
    let mut starts = Vec::with_capacity(plain.len());
    for c in &plain {
        starts.push(folded.len());
        folded.push_str(&fold(&c.to_string()));
    }
    let hit = term
        .filter(|t| !t.is_empty())
        .and_then(|t| folded.find(t))
        .map(|at| starts.partition_point(|s| *s <= at).saturating_sub(1))
        .unwrap_or(0);
    let from = hit.saturating_sub(LEN / 3);
    // Mejor empezar en una palabra entera.
    let from = if from == 0 {
        0
    } else {
        plain[from..hit]
            .iter()
            .position(|c| *c == ' ')
            .map_or(from, |i| from + i + 1)
    };
    let to = (from + LEN).min(plain.len());
    let mut out: String = plain[from..to].iter().collect();
    if from > 0 {
        out.insert(0, '…');
    }
    if to < plain.len() {
        out.push('…');
    }
    out.trim().to_string()
}

/// Texto en minúsculas y sin acentos, para comparar al buscar.
fn fold(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn fallback_name(id: &Id32) -> String {
    format!("usuario-{}", &hex(id)[..6])
}

/// Lo que toca en `device_profiles.ahead`, con los dos límites de hora en ?1 y
/// ?2. Lo que ya se enseñaba no se esconde porque mi reloj se atrase, ni
/// mientras vuelve a su hora.
const AHEAD: &str = "(CASE WHEN ts > ?2 THEN 2 WHEN ahead != 1 OR ts <= ?1 THEN 0 ELSE 1 END)";

/// De un perfil `d`: lo firma un equipo que sigue siendo de esa persona.
const LIVE_PROFILE: &str = "(d.device = d.person OR EXISTS (
        SELECT 1 FROM certs c JOIN accounts a ON a.person = c.person AND a.root = c.root
        WHERE c.person = d.person AND c.device = d.device))
     AND NOT EXISTS (
        SELECT 1 FROM revoked r JOIN accounts a ON a.person = r.person AND a.root = r.root
        WHERE r.person = d.person AND r.device = d.device)";

/// Lo que dice el `SignedProfile` de alguien, se vea o no, y su hora.
fn first_profile(db: &Connection, person: &Id32) -> Result<Option<(OwnProfile, u64)>> {
    Ok(db
        .prepare_cached(
            "SELECT iif(f.person IS NULL, p.name, f.name),
                    iif(f.person IS NULL, p.avatar, f.avatar),
                    iif(f.person IS NULL, p.status, f.status),
                    iif(f.person IS NULL, p.status_text, f.status_text), p.profile_ts
             FROM peers p LEFT JOIN first_profiles f ON f.person = p.id
             WHERE p.id = ?1 AND p.profile_sig IS NOT NULL",
        )?
        .query_row(params![person], |r| Ok((OwnProfile::read(r)?, r.get::<_, i64>(4)? as u64)))
        .optional()?)
}

/// Vuelve a decidir qué perfil se ve de una persona, tras cambiar uno o los
/// equipos que valen: el más reciente de los equipos que no estén de baja y, a
/// igual hora, el del equipo de clave menor. Quien solo tiene un equipo se
/// queda como está, con su `SignedProfile`.
fn refresh_profile(db: &Connection, person: &Id32) -> Result<()> {
    let many = db
        .prepare_cached("SELECT 1 FROM device_profiles WHERE person = ?1")?
        .exists(params![person])?;
    let moved = db
        .prepare_cached("SELECT 1 FROM first_profiles WHERE person = ?1")?
        .exists(params![person])?;
    let gone = is_revoked(db, person, &DeviceId::first_of(person))?;
    if !many && !moved && !gone {
        return Ok(());
    }
    let first = first_profile(db, person)?.map(|(first, _)| first);
    let seen = if many {
        db.prepare_cached(&format!(
            "SELECT d.name, d.avatar, d.status, d.status_text FROM device_profiles d
             WHERE d.person = ?1 AND d.ahead != 1 AND {LIVE_PROFILE}
             ORDER BY d.ahead, d.ts DESC, d.device LIMIT 1"
        ))?
        .query_row(params![person], OwnProfile::read)
        .optional()?
    } else {
        first.clone().filter(|_| !gone)
    };
    ensure_peer(db, person)?;
    db.execute(
        "UPDATE peers SET name = ?2, avatar = ?3, status = ?4, status_text = ?5 WHERE id = ?1",
        params![
            person,
            seen.as_ref().map(|l| &l.name),
            seen.as_ref().and_then(|l| l.avatar),
            seen.as_ref().map_or(0, |l| l.status),
            seen.as_ref().map_or("", |l| &l.status_text),
        ],
    )?;
    match first.filter(|f| seen.as_ref() != Some(f)) {
        Some(f) => db.execute(
            "INSERT OR REPLACE INTO first_profiles(person, name, avatar, status, status_text)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![person, f.name, f.avatar, f.status, f.status_text],
        )?,
        None => db.execute("DELETE FROM first_profiles WHERE person = ?1", params![person])?,
    };
    Ok(())
}

fn ensure_peer(db: &Connection, id: &Id32) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO peers(id) VALUES(?1)", params![id])?;
    Ok(())
}

fn create_dm(db: &Connection, log: &Id32, peer: &Id32, now: u64) -> Result<()> {
    ensure_peer(db, peer)?;
    db.execute(
        "INSERT OR IGNORE INTO logs(id, kind, peer, created) VALUES(?1, ?2, ?3, ?4)",
        params![log, KIND_DM, peer, now as i64],
    )?;
    Ok(())
}

fn log_info(db: &Connection, log: &Id32) -> Result<Option<LogInfo>> {
    Ok(db
        .query_row(
            "SELECT kind, owner, peer FROM logs WHERE id = ?1",
            params![log],
            |r| {
                Ok(LogInfo {
                    is_server: r.get::<_, i64>(0)? == KIND_SERVER,
                    owner: r.get(1)?,
                    peer: r.get(2)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn is_member(db: &Connection, log: &Id32, id: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM members WHERE log = ?1 AND member = ?2",
            params![log, id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// De qué persona es un autor del que tengo algo guardado.
fn person_of(db: &Connection, author: &AuthorId) -> Result<Id32> {
    Ok(db
        .prepare_cached("SELECT person FROM authors WHERE author = ?1")?
        .query_row(params![author.0], |r| r.get(0))
        .optional()?
        .unwrap_or(author.0))
}

/// La clave principal que vale de una persona, si la conozco.
fn root_of(db: &Connection, person: &Id32) -> Result<Option<(Id32, Vec<u8>)>> {
    Ok(db
        .prepare_cached(
            "SELECT r.root, r.root_pq FROM accounts a
             JOIN roots r ON r.person = a.person AND r.root = a.root WHERE a.person = ?1",
        )?
        .query_row(params![person], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

/// La clave post-cuántica de una principal de esa persona, valga o no.
fn root_key(db: &Connection, person: &Id32, root: &Id32) -> Result<Option<Vec<u8>>> {
    Ok(db
        .prepare_cached("SELECT root_pq FROM roots WHERE person = ?1 AND root = ?2")?
        .query_row(params![person, root], |r| r.get(0))
        .optional()?)
}

fn set_conflict(db: &Connection, person: &Id32) -> Result<()> {
    db.execute(
        "INSERT INTO accounts(person, conflict) VALUES(?1, 1)
         ON CONFLICT(person) DO UPDATE SET conflict = 1",
        params![person],
    )?;
    Ok(())
}

/// Si la clave que da nombre a una persona es la de un equipo suyo. No lo es
/// si se llama como su principal.
fn named_after_device(db: &Connection, person: &Id32) -> Result<bool> {
    Ok(!db
        .prepare_cached("SELECT 1 FROM accounts WHERE person = ?1 AND root = ?1")?
        .exists(params![person])?)
}

/// Si puedo tratar con ese equipo: ver `accounts.wary`.
fn has_first(db: &Connection, person: &Id32) -> Result<bool> {
    let wary = db
        .prepare_cached("SELECT 1 FROM accounts WHERE person = ?1 AND wary")?
        .exists(params![person])?;
    // Sabiendo que está de baja, ya se encarga lo que valga para una baja.
    let clear = !wary || is_revoked(db, person, &DeviceId::first_of(person))?;
    Ok(clear && named_after_device(db, person)?)
}

/// Si la principal que vale de esa persona certificó ese equipo.
fn certificate(db: &Connection, person: &Id32, device: &DeviceId) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM certs c JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE c.person = ?1 AND c.device = ?2",
        )?
        .exists(params![person, device.0])?)
}

fn is_revoked(db: &Connection, person: &Id32, device: &DeviceId) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM revoked r JOIN accounts a ON a.person = r.person AND a.root = r.root
             WHERE r.person = ?1 AND r.device = ?2",
        )?
        .exists(params![person, device.0])?)
}

/// Apunta que un equipo del dueño dice alojar un servidor, aunque lo diga
/// después de que lo dieran de baja y su evento no se guarde: quien se lo
/// creyó entonces le contó sus invitaciones. Lo firma él, y solo cuenta si es
/// de verdad un equipo del dueño.
fn note_host(db: &Connection, ev: &Event) -> Result<()> {
    let (log, owner, device) = (&ev.body.log, ev.person(), ev.device());
    if !matches!(ev.body.payload, Payload::ServerHost { host: Some(host) } if host == device)
        || log_info(db, log)?.is_none_or(|i| i.owner != Some(owner))
        || (device != DeviceId::first_of(&owner) && !certificate(db, &owner, &device)?)
    {
        return Ok(());
    }
    let new = db.execute(
        "INSERT OR IGNORE INTO hosted(log, device) VALUES(?1, ?2)",
        params![log, device.0],
    )? > 0;
    // La baja pudo llegar antes. Las mías no las conoce: sabiendo que está de
    // baja no se las di.
    if new && is_revoked(db, &owner, &device)? {
        forget_hosted(db, &owner, &device)?;
    }
    Ok(())
}

/// Un equipo de baja que alojaba servidores de esa persona conocía las
/// invitaciones de los demás miembros: con ellas, quien lo tenga podría entrar
/// como otro. Quien aloja ahora olvida las que le dieron, y cada miembro vuelve
/// a darle las que valgan.
fn forget_hosted(db: &Connection, person: &Id32, device: &DeviceId) -> Result<()> {
    db.execute(
        "DELETE FROM invites WHERE by IS NOT NULL AND log IN (
             SELECT h.log FROM hosted h JOIN logs l ON l.id = h.log
             WHERE h.device = ?2 AND l.owner = ?1)",
        params![person, device.0],
    )?;
    Ok(())
}

/// Lo que cambia al saber que una persona ha quitado equipos suyos.
fn device_gone(tx: &Transaction, person: &Id32, devices: &[DeviceId], me: &Id32) -> Result<()> {
    // Conocía mis claves: lo siguiente que escriba donde esté esa persona irá
    // con una nueva.
    tx.execute(
        "UPDATE epochs SET uses = ?1 WHERE mine = 1 AND log IN (
             SELECT id FROM logs WHERE kind = 0 AND (peer = ?2 OR ?2 = ?3)
             UNION SELECT log FROM members WHERE member = ?2)",
        params![EPOCH_MAX_USES, person, me],
    )?;
    // Sus invitaciones se anulan todas, desde el equipo que sea: las que haga
    // a partir de ahora ya valen. Las mías no llevan `by`.
    tx.execute("DELETE FROM invites WHERE by = ?1", params![person])?;
    if person == me {
        tx.execute("UPDATE invites SET voided = 1 WHERE by IS NULL", [])?;
    }
    for device in devices {
        forget_hosted(tx, person, device)?;
        // Las mías se quedan, marcadas. Las que haga desde ahora valen.
        tx.execute(
            "UPDATE invites SET voided = 1 WHERE by IS NULL AND log IN (
                 SELECT h.log FROM hosted h JOIN logs l ON l.id = h.log
                 WHERE h.device = ?2 AND l.owner = ?1)",
            params![person, device.0],
        )?;
    }
    Ok(())
}

/// Si una baja no aporta nada o no se puede admitir, qué contestar. Lo que se
/// guarda de cada persona queda así acotado por lo que es de verdad suyo:
/// nadie puede llenar con bajas inventadas lo que los demás se cuentan.
fn spare_revoke(
    tx: &Transaction,
    person: &Id32,
    root: &Id32,
    device: &DeviceId,
    cut: Option<&ClaimCut>,
    me: &Id32,
) -> Result<Option<Learned>> {
    let gone = tx
        .prepare_cached("SELECT 1 FROM revoked WHERE person = ?1 AND root = ?2 AND device = ?3")?
        .exists(params![person, root, device.0])?;
    match cut {
        None => {
            let again = tx
                .prepare_cached(
                    "SELECT 1 FROM claims WHERE person = ?1 AND kind = 2 AND root = ?2
                     AND device = ?3 AND log IS NULL",
                )?
                .exists(params![person, root, device.0])?;
            if again {
                return Ok(Some(Learned::Known));
            }
        }
        Some(cut) => {
            let before: Option<(i64, Id32)> = tx
                .query_row(
                    "SELECT seq, digest FROM cuts
                     WHERE person = ?1 AND root = ?2 AND device = ?3 AND log = ?4",
                    params![person, root, device.0, cut.log],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if before.is_some_and(|b| (cut.seq.min(i64::MAX as u64) as i64, cut.digest) >= b) {
                return Ok(Some(Learned::Known));
            }
            // De un registro que no tengo, ni estoy a punto de tener, solo
            // interesa saber que el equipo está de baja.
            let mine = person == me
                || cut.log == dm_log_id(person, me)
                || log_info(tx, &cut.log)?.is_some()
                || tx
                    .prepare_cached("SELECT 1 FROM pending_joins WHERE log = ?1")?
                    .exists(params![cut.log])?;
            if gone && !mine {
                return Ok(Some(Learned::Rejected));
            }
        }
    }
    // De equipos sin certificado, por si llega antes la baja, unos pocos.
    let certified = *device == DeviceId::first_of(person)
        || tx
            .prepare_cached("SELECT 1 FROM certs WHERE person = ?1 AND root = ?2 AND device = ?3")?
            .exists(params![person, root, device.0])?;
    if !gone && !certified {
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM revoked r WHERE r.person = ?1 AND r.root = ?2 AND r.device != ?1
             AND NOT EXISTS (SELECT 1 FROM certs c
                 WHERE c.person = r.person AND c.root = r.root AND c.device = r.device)",
            params![person, root],
            |r| r.get(0),
        )?;
        if n as usize >= MAX_DEVICES {
            return Ok(Some(Learned::Rejected));
        }
    }
    Ok(None)
}

/// Una baja que no puede quedarse fuera por ningún tope: la de un equipo que
/// es suyo, y hasta dónde vale en cada registro que tengo. No pueden ser
/// más que sus equipos por mis registros.
fn urgent(db: &Connection, claim: &Claim) -> Result<bool> {
    let Claim::Revoke { person, root, device, cut, .. } = claim else {
        return Ok(false);
    };
    let theirs = *device == DeviceId::first_of(person) || certificate(db, person, device)?;
    if !theirs || root_of(db, person)?.is_none_or(|(r, _)| r != *root) {
        return Ok(false);
    }
    if !is_revoked(db, person, device)? {
        return Ok(true);
    }
    let Some(cut) = cut else {
        return Ok(false);
    };
    Ok(log_info(db, &cut.log)?.is_some()
        && matches!(cut_of(db, person, device, &cut.log)?, Cut::Unknown))
}

/// Qué vale de un equipo dado de baja en un registro.
enum Cut {
    /// No está de baja.
    Live,
    /// Vale hasta ese número.
    At(u64),
    /// Está de baja, pero aún no sé hasta dónde vale aquí.
    Unknown,
}

fn cut_of(db: &Connection, person: &Id32, device: &DeviceId, log: &Id32) -> Result<Cut> {
    if !is_revoked(db, person, device)? {
        return Ok(Cut::Live);
    }
    let seq: Option<i64> = db
        .query_row(
            "SELECT c.seq FROM cuts c
             JOIN accounts a ON a.person = c.person AND a.root = c.root
             WHERE c.person = ?1 AND c.device = ?2 AND c.log = ?3",
            params![person, device.0, log],
            |r| r.get(0),
        )
        .optional()?;
    Ok(seq.map_or(Cut::Unknown, |n| Cut::At(n as u64)))
}

/// Si esa persona tiene algo que ver conmigo: soy yo, hablo con ella,
/// comparte un servidor, tengo su código o guardo algo que escribió.
fn related(db: &Connection, person: &Id32, me: &Id32) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT ?1 = ?2
                 OR EXISTS(SELECT 1 FROM logs WHERE peer = ?1 OR owner = ?1)
                 OR EXISTS(SELECT 1 FROM members WHERE member = ?1)
                 OR EXISTS(SELECT 1 FROM accounts WHERE person = ?1 AND pin IS NOT NULL)
                 OR EXISTS(SELECT 1 FROM pending_joins WHERE inviter = ?1)
                 OR EXISTS(SELECT 1 FROM logs l JOIN events e ON e.log = l.id
                           WHERE e.author = ?1
                              OR e.author IN (SELECT author FROM authors WHERE person = ?1))",
        )?
        .query_row(params![person, me], |r| r.get(0))?)
}

/// Los eventos que tengo de un autor en un registro, en orden.
fn author_ids(db: &Connection, log: &Id32, author: &AuthorId) -> Result<Vec<Id32>> {
    let mut q =
        db.prepare_cached("SELECT id FROM events WHERE log = ?1 AND author = ?2 ORDER BY seq")?;
    let rows = q.query_map(params![log, author.0], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn max_seq(db: &Connection, log: &Id32, author: &AuthorId) -> Result<u64> {
    let n: Option<i64> = db.query_row(
        "SELECT MAX(seq) FROM events WHERE log = ?1 AND author = ?2",
        params![log, author.0],
        |r| r.get(0),
    )?;
    Ok(n.unwrap_or(0) as u64)
}

/// El último número de ese autor antes del primero suyo firmado a la hora
/// `before` o después: hasta ahí cuenta lo de quien está fuera por una orden
/// sin lista.
///
/// Se corta en el primero firmado a esa hora o después, aunque detrás haya
/// otros firmados antes (su reloj fue hacia atrás). Antes se miraba evento a
/// evento, pero una lista solo puede decir «hasta el número N»: si llegara a
/// uno de después, daría por bueno lo escrito tras la expulsión. Se acepta
/// perder esos pocos, que solo existen si el reloj del expulsado retrocedió,
/// a cambio de no legitimar nada de después. El resultado depende solo de los
/// eventos que se tienen, no del orden en que llegaron, y el hueco corta por
/// lo mismo: sin el que falta no se sabe su hora.
fn seq_before(db: &Connection, log: &Id32, author: &AuthorId, before: u64) -> Result<u64> {
    let mut q = db.prepare_cached("SELECT seq, body FROM events WHERE log = ?1 AND author = ?2 ORDER BY seq")?;
    let mut rows = q.query(params![log, author.0])?;
    let mut upto = 0;
    while let Some(r) = rows.next()? {
        let (seq, body): (i64, Vec<u8>) = (r.get(0)?, r.get(1)?);
        // Con un hueco no se puede saber qué falta: hasta ahí.
        if seq as u64 != upto + 1 || decode_body(&body).is_none_or(|b| b.ts >= before) {
            break;
        }
        upto = seq as u64;
    }
    Ok(upto)
}

/// Hasta qué número de `author`, de quien está fuera por la orden sin lista
/// `order`, cuenta lo suyo al fijarla con un sello.
///
/// - Una salida: en el equipo con que salió, lo anterior a ella.
/// - Una expulsión o un veto que firmó este mismo equipo (`me`): lo que ya
///   tenía al firmarla, por orden de llegada, como diría su lista. También lo
///   firmado antes por la hora (`seq_before`), aunque llegara después.
/// - Lo demás, solo por la hora: el orden de llegada de otro equipo no dice
///   qué conocía quien la firmó. Ahí un mensaje con el reloj adelantado sí
///   corta lo que esa persona escribió detrás.
fn sealed_upto(db: &Connection, log: &Id32, me: &AuthorId, order: &Id32, author: &AuthorId) -> Result<u64> {
    let found: Option<(i64, Vec<u8>)> = db
        .prepare_cached("SELECT n, body FROM events WHERE log = ?1 AND id = ?2")?
        .query_row(params![log, order], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((n, out)) = found.and_then(|(n, body)| Some((n, decode_body(&body)?))) else { return Ok(0) };
    if matches!(out.payload, Payload::MemberLeave) && out.author == *author {
        return Ok(out.seq.saturating_sub(1));
    }
    let by_time = seq_before(db, log, author, out.ts)?;
    if out.author != *me || matches!(out.payload, Payload::MemberLeave) {
        return Ok(by_time);
    }
    let had: Option<i64> = db
        .prepare_cached("SELECT MAX(seq) FROM events WHERE log = ?1 AND author = ?2 AND n < ?3")?
        .query_row(params![log, author.0, n], |r| r.get(0))?;
    Ok(by_time.max(had.unwrap_or(0).max(0) as u64))
}

/// Huella de la historia de un autor hasta su número `seq` (ceros en el 0).
/// `None` si no tengo ese evento.
fn chain_at(db: &Connection, log: &Id32, author: &AuthorId, seq: u64) -> Result<Option<[u8; 32]>> {
    if seq == 0 {
        return Ok(Some([0; 32]));
    }
    Ok(db
        .prepare_cached(
            "SELECT a.chain FROM events e JOIN arrivals a ON a.n = e.n
             WHERE e.log = ?1 AND e.author = ?2 AND e.seq = ?3",
        )?
        .query_row(params![log, author.0, seq as i64], |r| r.get::<_, Option<[u8; 32]>>(0))
        .optional()?
        .flatten())
}

/// Si es una base con eventos de una versión anterior, sin acabar de poner al
/// día. Se mira antes de tocar nada.
fn to_update(db: &Connection) -> Result<bool> {
    let has = |table: &str| -> Result<bool> {
        Ok(db
            .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")?
            .exists(params![table])?)
    };
    if !has("events")? || !has("meta")? || !db.prepare("SELECT 1 FROM events")?.exists([])? {
        return Ok(false);
    }
    // La marca que se pone al final de todo.
    Ok(!db.prepare("SELECT 1 FROM meta WHERE key = 'orders_filled' AND value = X'31'")?.exists([])?
        || !has("arrivals")?)
}

/// Hasta qué evento se sabe que los míos llevan la firma post-cuántica.
const PQ_SIGNED: &str = "pq_signed_to";

fn set_pq_signed(db: &Connection, n: i64) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", params![PQ_SIGNED, n])?;
    Ok(())
}

/// Cuántos eventos se apuntan en `arrivals` en cada tanda.
const ARRIVALS_BATCH: i64 = 5_000;
/// Cada cuántos se avisa de por dónde va.
const REPORT_EVERY: u64 = 500;

/// Apunta en `arrivals` los eventos de una base anterior: la huella de cada
/// uno y, si es un mensaje, la hora con que se enseñaba.
///
/// Va por orden de guardado y por tandas, cada una en su transacción: si se
/// corta, al volver a abrir sigue desde lo último apuntado. No reescribe
/// `events`, que lleva varios KB de firmas por evento.
///
/// De paso apunta qué cambia cada uno (`content::fill_targets`), para leer
/// una sola vez los eventos. Si eso falla, se queda para `fill_targets`.
fn fill_arrivals(db: &Connection) -> Result<()> {
    let top = |table: &str| -> Result<i64> {
        Ok(db.query_row(&format!("SELECT COALESCE(MAX(n), 0) FROM {table}"), [], |r| r.get(0))?)
    };
    let last = top("events")?;
    let mut from = top("arrivals")?;
    if from >= last {
        return Ok(());
    }
    // Bases de pruebas de antes de esta tabla, con la hora en `events`.
    let in_events: bool = db.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('events') WHERE name = 'llegada'",
        [],
        |r| Ok(r.get::<_, i64>(0)? > 0),
    )?;
    let shown = if in_events { "COALESCE(e.llegada, m.ts)" } else { "m.ts" };
    // Hasta dónde va cada autor: lo de cada uno se guardó en orden.
    let mut heads: HashMap<(Id32, AuthorId), (u64, [u8; 32])> = HashMap::new();
    let start = from;
    let count = |n: i64| (n - start).max(0) as u64;
    let mut seen = 0;
    let mut index = content::index_from(db)? == Some(from);
    // Si todos llevan la firma post-cuántica, `resign_own` no los vuelve a mirar.
    let mut signed = start == 0;
    while from < last {
        crate::progress::report(count(from), count(last));
        let tx = db.unchecked_transaction()?;
        {
            let mut q = tx.prepare(&format!(
                "SELECT e.n, e.log, e.author, e.seq, e.id, {shown}, e.body, e.pq_sig IS NULL FROM events e
                 LEFT JOIN messages m ON m.id = e.id
                 WHERE e.n > ?1 ORDER BY e.n LIMIT ?2"
            ))?;
            let mut put = tx.prepare("INSERT INTO arrivals(n, chain, llegada) VALUES(?1, ?2, ?3)")?;
            let mut rows = q.query(params![from, ARRIVALS_BATCH])?;
            while let Some(r) = rows.next()? {
                let (n, log, author, seq): (i64, Id32, AuthorId, u64) =
                    (r.get(0)?, r.get(1)?, AuthorId(r.get(2)?), r.get::<_, i64>(3)? as u64);
                let (id, llegada): (Id32, Option<i64>) = (r.get(4)?, r.get(5)?);
                let before = seq.saturating_sub(1);
                let prev = match heads.get(&(log, author)) {
                    Some((s, chain)) if *s == before => *chain,
                    _ => chain_at(&tx, &log, &author, before)?.unwrap_or([0; 32]),
                };
                let chain = chain_next(&prev, &id);
                put.execute(params![n, chain, llegada])?;
                heads.insert((log, author), (seq, chain));
                if index {
                    let body: Vec<u8> = r.get(6)?;
                    if let Err(e) = content::index_event(&tx, n, &id, &log, &body) {
                        warn!("no se pudo apuntar qué cambia el evento {n}: {e}");
                        index = false;
                    }
                }
                signed &= !r.get::<_, bool>(7)?;
                from = n;
                // Por leídos y no por su número: con huecos en los números
                // pasarían miles sin avisar.
                seen += 1;
                if seen % REPORT_EVERY == 0 {
                    crate::progress::report(count(n), count(last));
                }
            }
        }
        // Si no se pudo, se repite entera desde donde iba la marca.
        if index {
            content::set_index_from(&tx, from)?;
        }
        if signed && from >= last {
            set_pq_signed(&tx, from)?;
        }
        tx.commit()?;
    }
    // Lo que queda (órdenes, firmas) no tiene cifra.
    crate::progress::report(count(last), count(last));
    Ok(())
}

/// Si el evento cuenta como orden: lo que cambia las reglas o la gente del
/// servidor, también altas y salidas.
pub(crate) fn is_order(payload: &Payload) -> bool {
    rules(payload)
        || matches!(
            payload,
            Payload::ServerCreate { .. } | Payload::MemberAdd { .. } | Payload::MemberLeave
        )
}

/// Cuántos autores de la lista de una orden se guardan, contando desde el
/// principio. En la red caben `MAX_KNOWN` (256), pero guardar tantos por
/// cada orden deja a un miembro llenar la tabla `known` firmando órdenes.
/// Las listas propias se hacen con este mismo tope y en orden de
/// importancia (la respuesta de quien recibe el servidor al cederlo, el
/// afectado, quien dio órdenes sobre lo mismo, el dueño, los
/// administradores y el resto), y lo que no cabe va en las siguientes, así
/// que 64 da de sobra para el afectado y quienes deciden; el resto se
/// conoce una orden más tarde.
const MAX_KNOWN_KEPT: usize = 64;
/// Cuántos sellos seguidos se firman de una persona. Si faltara alguno, el
/// nodo sigue la próxima vez que se pone al día (`stale_to_resign`).
const SEAL_ROUNDS: usize = 64;
const _: () = assert!(MAX_KNOWN_KEPT <= MAX_KNOWN);

/// Sobre qué es una orden: una persona o un canal.
#[derive(PartialEq, Eq)]
enum Subject {
    Person(Id32),
    Channel(ChannelId),
}

/// Sobre qué es una orden, para poner antes en su lista a quien dio otras
/// sobre lo mismo.
fn subject(payload: &Payload) -> Option<Subject> {
    if let Some(person) = affected(payload) {
        return Some(Subject::Person(person));
    }
    match payload {
        Payload::ChannelCreate { channel, .. }
        | Payload::VoiceChannelCreate { channel, .. }
        | Payload::ChannelRename { channel, .. }
        | Payload::ChannelDelete { channel }
        | Payload::ChannelVideo { channel } => Some(Subject::Channel(*channel)),
        _ => None,
    }
}

/// A quién afecta una orden, además de a quien la firma.
fn affected(payload: &Payload) -> Option<Id32> {
    match payload {
        Payload::MemberAdd { member }
        | Payload::MemberRemove { member }
        | Payload::MemberBan { member, .. }
        | Payload::MemberSeal { member, .. }
        | Payload::MemberRole { member, .. }
        | Payload::MemberMute { member, .. }
        | Payload::MemberHandle { member, .. } => Some(*member),
        _ => None,
    }
}

/// Guarda lo que dice conocer quien firma `ev`, y apunta las huellas que no
/// coinciden con lo que ya tengo.
/// Si esa persona es la dueña o alguna orden la dio de alta, valga o no.
fn ever_admitted(db: &Connection, log: &Id32, person: &Id32) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM orders WHERE log = ?1 AND added = ?2
             UNION ALL SELECT 1 FROM logs WHERE id = ?1 AND owner = ?2 LIMIT 1",
        )?
        .exists(params![log, person])?)
}

fn store_known(tx: &Transaction, ev: &Event, known: &Known) -> Result<()> {
    let b = &ev.body;
    // Solo las primeras filas, por posición: lo que ya ha llegado no cuenta,
    // así todos los equipos guardan lo mismo de la misma orden. (Antes había
    // además un tope de autores sin nada en el servidor, pero dependía de lo
    // ya llegado y dos equipos podían acabar con listas distintas.)
    for (author, upto, chain) in known.authors.iter().take(MAX_KNOWN_KEPT) {
        if *upto == 0 || *upto > i64::MAX as u64 {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO known(log, signer, seq, author, upto, chain)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![b.log, b.author.0, b.seq as i64, author.0, *upto as i64, chain],
        )?;
        if let Some(mine) = chain_at(tx, &b.log, author, *upto)?
            && &mine != chain
        {
            tx.execute(
                "INSERT OR IGNORE INTO forks(log, author, signer) VALUES(?1, ?2, ?3)",
                params![b.log, author.0, b.author.0],
            )?;
        }
    }
    Ok(())
}

/// Lo que pongo detrás de una orden mía: de los autores que han dado
/// órdenes en el servidor y de los del afectado, lo que ha cambiado desde
/// mi lista anterior. Lo que no cabe entra en las siguientes, porque sigue
/// contando como cambiado.
fn build_known(db: &Connection, log: &Id32, me: &AuthorId, payload: &Payload) -> Result<Known> {
    let mut who: HashSet<AuthorId> = HashSet::new();
    {
        let mut q = db.prepare_cached("SELECT DISTINCT author FROM orders WHERE log = ?1")?;
        for a in q.query_map(params![log], |r| r.get::<_, [u8; 32]>(0))? {
            who.insert(AuthorId(a?));
        }
    }
    // Al ceder, la respuesta de quien recibe el servidor: va la primera, para
    // que la orden la cite y todos la guarden aunque esa persona esté fuera.
    // La cesión es mía, así que basta con leerla, sin comprobar la firma.
    let pass_to: Option<(Id32, Id32)> = match payload {
        Payload::ServerAct { body, .. } => postcard::from_bytes::<crate::account::ServerAct>(body)
            .ok()
            .and_then(|act| match act.act {
                crate::account::Act::Pass { to, answer, .. } => Some((to, answer)),
                crate::account::Act::Delete => None,
            }),
        _ => None,
    };
    let answer: Option<(AuthorId, u64)> = match &pass_to {
        Some((_, id)) => db
            .prepare_cached("SELECT author, seq FROM events WHERE log = ?1 AND id = ?2")?
            .query_row(params![log, id], |r| Ok((AuthorId(r.get::<_, [u8; 32]>(0)?), r.get::<_, i64>(1)?)))
            .optional()?
            .map(|(a, n)| (a, n.max(0) as u64)),
        None => None,
    };
    // Al salir, el afectado soy yo: van todos mis equipos, para que cuente
    // lo que escribí desde cualquiera. Al ceder, quien recibe el servidor.
    let target = match payload {
        Payload::MemberLeave => Some(person_of(db, me)?),
        Payload::ServerAct { .. } => pass_to.map(|(to, _)| to),
        _ => affected(payload),
    };
    let mut first: HashSet<AuthorId> = HashSet::new();
    if let Some(person) = target {
        first.insert(AuthorId::first_of(&person));
        let mut q = db.prepare_cached(
            "SELECT DISTINCT e.author FROM events e
             LEFT JOIN authors a ON a.author = e.author
             WHERE e.log = ?1 AND (e.author = ?2 OR a.person = ?2)",
        )?;
        for a in q.query_map(params![log, person], |r| r.get::<_, [u8; 32]>(0))? {
            first.insert(AuthorId(a?));
        }
    }
    who.extend(first.iter().copied());
    if let Some((author, _)) = answer {
        who.insert(author);
    }
    who.remove(me);
    // Quien dio otras órdenes sobre lo mismo va justo detrás del afectado.
    let mut same: HashSet<AuthorId> = HashSet::new();
    if let Some(about) = subject(payload) {
        let mut q = db.prepare_cached(
            "SELECT o.author, e.body FROM orders o JOIN events e ON e.n = o.n WHERE o.log = ?1",
        )?;
        let rows = q.query_map(params![log], |r| Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        for row in rows {
            let (author, body) = row?;
            if decode_body(&body).and_then(|b| subject(&b.payload)).is_some_and(|s| s == about) {
                same.insert(AuthorId(author));
            }
        }
    }
    // Lo que ya dije en listas anteriores.
    let mut said: HashMap<AuthorId, u64> = HashMap::new();
    {
        let mut q = db.prepare_cached(
            "SELECT author, MAX(upto) FROM known WHERE log = ?1 AND signer = ?2 GROUP BY author",
        )?;
        for row in q.query_map(params![log, me.0], |r| Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, i64>(1)?)))? {
            let (a, n) = row?;
            said.insert(AuthorId(a), n as u64);
        }
    }
    let Some(info) = log_info(db, log)? else { return Ok(Known { authors: Vec::new() }) };
    let owner = info.owner;
    // Prioridad: la respuesta a una cesión, el afectado, quien dio órdenes
    // sobre lo mismo, el dueño, los administradores y el resto por lo más
    // reciente.
    // Si el afectado está fuera por una orden sin lista, de lo suyo solo
    // cuenta lo firmado antes de ella: la lista no conoce más, para no
    // legitimar lo que escribió después.
    // Un alta sí conoce lo de después: si no, no conocería la salida y no
    // haría volver a nadie. Lo que firmó fuera cuenta igual al volver.
    let mut before: Option<u64> = match target {
        // Un sello, según la orden que fija (`sealed_upto`).
        Some(_) if matches!(payload, Payload::MemberAdd { .. } | Payload::MemberSeal { .. }) => None,
        Some(person) => db
            .prepare_cached("SELECT before_ts FROM kept WHERE log = ?1 AND person = ?2")?
            .query_row(params![log, person], |r| r.get::<_, i64>(0))
            .optional()?
            .map(|t| t.max(0) as u64),
        None => None,
    };
    // El cese automático de un administrador readmitido tras una expulsión
    // sin lista (`stale_roles`): tampoco conoce lo que firmó después de
    // ella. Es raro: calcular las órdenes aquí no pesa.
    //
    // Lo de antes y lo de después se separa por la hora que firmó la
    // expulsada (`seq_before`): podría haber firmado con la hora atrasada
    // para que algo suyo pase por anterior. Es la misma debilidad que ya se
    // acepta con `Keep` en las órdenes sin lista.
    if before.is_none()
        && let Payload::MemberRole { member, admin: false, seq: orders::AUTO_CEASE } = payload
    {
        let st = orders::compute(log, load_orders(db, log)?);
        before = st.stale_roles.get(member).copied();
    }
    let mut entries = Vec::new();
    for author in who {
        let mut seq = max_seq(db, log, &author)?;
        if let Some(before) = before
            && first.contains(&author)
        {
            seq = seq.min(seq_before(db, log, &author, before)?);
        }
        // Un alta conoce lo de después (ver arriba); el sello y la cesión
        // dicen lo suyo del afectado.
        let whole = match payload {
            Payload::MemberAdd { .. } => true,
            Payload::MemberSeal { .. } | Payload::ServerAct { .. } => first.contains(&author),
            _ => false,
        };
        if !whole && let Some(upto) = counted_upto(db, log, &author, &info)? {
            seq = seq.min(upto);
        }
        if let Payload::MemberSeal { order, .. } = payload
            && first.contains(&author)
        {
            seq = seq.min(sealed_upto(db, log, me, order, &author)?);
        }
        // La respuesta a la cesión se cita siempre, aunque quien la firmó
        // esté fuera desde antes.
        let is_answer = answer.is_some_and(|(a, _)| a == author);
        if let Some((a, n)) = answer
            && a == author
        {
            seq = seq.max(n);
        }
        if seq == 0 || said.get(&author).is_some_and(|n| *n >= seq) {
            continue;
        }
        let Some(chain) = chain_at(db, log, &author, seq)? else { continue };
        let person = person_of(db, &author)?;
        let rank = if is_answer {
            0
        } else if first.contains(&author) {
            1
        } else if same.contains(&author) {
            2
        } else if Some(person) == owner {
            3
        } else if is_admin(db, log, &person)? {
            4
        } else {
            5
        };
        let latest: i64 = db.query_row(
            "SELECT MAX(n) FROM events WHERE log = ?1 AND author = ?2",
            params![log, author.0],
            |r| r.get(0),
        )?;
        entries.push((rank, -latest, author, seq, chain));
    }
    entries.sort();
    Ok(Known {
        authors: entries.into_iter().take(MAX_KNOWN_KEPT).map(|(_, _, a, n, c)| (a, n, c)).collect(),
    })
}

/// Las órdenes guardadas de un servidor, con lo que conocía cada una.
fn load_orders(db: &Connection, log: &Id32) -> Result<Vec<orders::Order>> {
    let mut q = db.prepare_cached(
        "SELECT o.n, o.list, e.id, e.body, e.sig FROM orders o JOIN events e ON e.n = o.n
         WHERE o.log = ?1 ORDER BY o.n",
    )?;
    let rows = q.query_map(params![log], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, Id32>(2)?, r.get::<_, Vec<u8>>(3)?, r.get::<_, Vec<u8>>(4)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (n, list, id, body, sig) = row?;
        let Some(b) = decode_body(&body) else { continue };
        let ev = Event::stored(id, b, SignedEvent { body: Vec::new(), sig, pq_sig: Vec::new() });
        let (person, device, b) = (ev.person(), ev.device(), ev.body);
        // Solo crea el servidor quien lo creó de verdad: su registro sale de
        // su clave y de esa semilla.
        if let Payload::ServerCreate { nonce, .. } = &b.payload
            && server_log_id(&person, nonce) != *log
        {
            continue;
        }
        let mut knows = HashMap::from([(b.author, b.seq.saturating_sub(1))]);
        // Un nombramiento de la versión publicada dice hasta qué número del
        // primer equipo del afectado conocía.
        if !list && let Payload::MemberRole { member, seq, .. } = &b.payload {
            let first = AuthorId::first_of(member);
            let e = knows.entry(first).or_insert(0);
            *e = (*e).max(*seq);
        }
        out.push(orders::Order {
            n,
            id,
            author: b.author,
            person,
            device,
            seq: b.seq,
            ts: b.ts,
            mts: b.ts,
            payload: b.payload,
            list,
            knows,
        });
    }
    // Lo que conocía cada orden con lista: lo comprobado de las listas de su
    // firmante hasta ella. Una pasada por firmante, en orden de número.
    let mut lists: HashMap<AuthorId, Vec<(u64, AuthorId, u64)>> = HashMap::new();
    {
        let mut q = db.prepare_cached(
            "SELECT k.signer, k.seq, k.author, k.upto FROM known k
             JOIN events e ON e.log = k.log AND e.author = k.author AND e.seq = k.upto
             JOIN arrivals a ON a.n = e.n AND a.chain = k.chain
             WHERE k.log = ?1",
        )?;
        let rows = q.query_map(params![log], |r| {
            Ok((AuthorId(r.get(0)?), r.get::<_, i64>(1)? as u64, AuthorId(r.get(2)?), r.get::<_, i64>(3)? as u64))
        })?;
        for row in rows {
            let (signer, seq, author, upto) = row?;
            lists.entry(signer).or_default().push((seq, author, upto));
        }
    }
    let mut by_signer: HashMap<AuthorId, Vec<usize>> = HashMap::new();
    for (i, o) in out.iter().enumerate() {
        by_signer.entry(o.author).or_default().push(i);
    }
    for (signer, mut idx) in by_signer {
        idx.sort_by_key(|i| out[*i].seq);
        let mut rows = lists.remove(&signer).unwrap_or_default();
        rows.sort_by_key(|r| r.0);
        let mut seen: HashMap<AuthorId, u64> = HashMap::new();
        let mut next = 0;
        // La hora de cada orden sin bajar nunca: de dos órdenes sin lista
        // decide la hora, y así no se forman corros con relojes atrasados.
        let mut mts = 0;
        for i in idx {
            let o = &mut out[i];
            while next < rows.len() && rows[next].0 <= o.seq {
                let (_, author, upto) = rows[next];
                let e = seen.entry(author).or_insert(0);
                *e = (*e).max(upto);
                next += 1;
            }
            mts = mts.max(o.ts);
            o.mts = mts;
            if o.list {
                for (author, upto) in &seen {
                    let e = o.knows.entry(*author).or_insert(0);
                    *e = (*e).max(*upto);
                }
            }
        }
    }
    Ok(out)
}

/// Vuelve a calcular lo que dicen las órdenes de un servidor y lo deja en
/// las tablas. Devuelve si algo cambió y qué órdenes valen.
fn recompute(tx: &Transaction, log: &Id32, me: &Id32) -> Result<(Option<Changes>, HashSet<i64>)> {
    tx.prepare_cached("DELETE FROM meta WHERE key = 'recalc:' || hex(?1)")?.execute(params![log])?;
    let st = orders::compute(log, load_orders(tx, log)?);
    if st.owner == [0; 32] {
        return Ok((None, st.valid));
    }
    let mut cuts: Vec<(Id32, Vec<(AuthorId, u64)>)> = st
        .cuts
        .iter()
        .map(|(p, c)| {
            let mut c: Vec<_> = c.iter().map(|(a, n)| (*a, *n)).collect();
            c.sort();
            (*p, c)
        })
        .collect();
    cuts.sort();
    // En la huella va todo lo que `materialize` deja en las tablas, también
    // desde qué número era cada uno administrador o dueño: si cambia solo
    // eso (llega lo que citaba un cese), hay que volver a escribirlo.
    let print = format!(
        "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
        st.turns,
        st.admin_spans(),
        owner_spans(&st.turns),
        st.hidden,
        st.admins,
        st.members,
        cuts,
        st.keeps,
        st.times,
        st.channels,
        st.name,
        st.icon,
        st.description,
        (st.invites_closed, st.invites_ts),
        st.host,
        st.file_limits,
        st.file_policies,
        st.mutes,
        st.handles,
        st.removed,
        st.deleted,
    );
    let print = *blake3::hash(print.as_bytes()).as_bytes();
    let key = format!("orders:{}", hex(log));
    let before: Option<Vec<u8>> = tx
        .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
        .optional()?;
    if before.as_deref() == Some(&print[..]) {
        return Ok((None, st.valid));
    }
    tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", params![key, &print[..]])?;
    let changes = materialize(tx, log, &st, me)?;
    Ok((Some(changes), st.valid))
}

/// Deja en las tablas lo que dicen las órdenes.
fn materialize(tx: &Transaction, log: &Id32, st: &orders::State, me: &Id32) -> Result<Changes> {
    let mut changes = Changes::default();
    if st.deleted {
        let deleted: bool = tx.query_row("SELECT deleted FROM logs WHERE id = ?1", params![log], |r| r.get(0))?;
        if !deleted {
            delete_server(tx, log)?;
            changes.deleted = true;
            changes.erased = true;
        }
        return Ok(changes);
    }
    tx.execute(
        "UPDATE logs SET name = COALESCE(?1, name), icon = ?2, description = ?3,
             invites_closed = ?4, invites_ts = ?5, host = ?6
         WHERE id = ?7",
        params![
            st.name,
            st.icon,
            st.description,
            st.invites_closed,
            st.invites_ts as i64,
            st.host.map(|d| d.0),
            log
        ],
    )?;
    // Lo que había, para rehacer el contenido que dependa de lo que cambie.
    let old_kept: BTreeMap<Id32, u64> = {
        let mut q = tx.prepare_cached("SELECT person, before_ts FROM kept WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let old_reach: HashMap<AuthorId, u64> = {
        let mut q = tx.prepare_cached("SELECT author, upto FROM reach WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((AuthorId(r.get(0)?), r.get::<_, i64>(1)? as u64)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let old_mutes: BTreeSet<(Id32, i64, i64)> = {
        let mut q = tx.prepare_cached("SELECT member, at, until FROM mutes WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let old_removed: BTreeMap<Id32, bool> = {
        let mut q = tx.prepare_cached("SELECT message, by_owner FROM removed WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let old_files: (Vec<(i64, i64)>, Vec<(i64, bool)>) = (
        {
            let mut q = tx.prepare_cached("SELECT at, bytes FROM file_limits WHERE log = ?1 ORDER BY at")?;
            q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        },
        {
            let mut q = tx.prepare_cached("SELECT at, open FROM file_policies WHERE log = ?1 ORDER BY at")?;
            q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        },
    );
    let mut redo: BTreeSet<content::Key> = BTreeSet::new();
    // Quién está dentro.
    let old: BTreeSet<Id32> = {
        let mut q = tx.prepare_cached("SELECT member FROM members WHERE log = ?1")?;
        q.query_map(params![log], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    for gone in old.difference(&st.members) {
        tx.execute("DELETE FROM members WHERE log = ?1 AND member = ?2", params![log, gone])?;
        // Quien se va conocía mi clave: lo siguiente que escriba irá con
        // una nueva, que ya no recibe.
        tx.execute(
            "UPDATE epochs SET uses = ?1 WHERE log = ?2 AND mine = 1",
            params![EPOCH_MAX_USES, log],
        )?;
        let kicked = st.times.get(gone).is_some_and(|t| t.kick.is_some());
        if kicked {
            drop_waiting(tx, log, gone)?;
        }
        if gone == me {
            leave_log(tx, log)?;
            changes.me = Some(false);
            changes.expelled = kicked;
        } else {
            changes.left.push(*gone);
        }
    }
    // Si vuelvo a estar dentro (lo que me dejó fuera era provisional, o me
    // han vuelto a admitir), el servidor vuelve.
    if (st.members.contains(me) || st.owner == *me) && !old.contains(me) {
        tx.execute("UPDATE logs SET gone = 0 WHERE id = ?1 AND deleted = 0 AND hidden = 0", params![log])?;
        changes.me = Some(true);
    }
    // Esconder sin palabras se deshace si deja de valer.
    let was_hidden: i64 = tx.query_row("SELECT hidden FROM logs WHERE id = ?1", params![log], |r| r.get(0))?;
    match st.hidden {
        Some(at) if was_hidden == 0 => {
            tx.execute("UPDATE logs SET hidden = ?1, gone = 1 WHERE id = ?2", params![at as i64, log])?;
            changes.deleted = true;
        }
        None if was_hidden != 0 => {
            tx.execute("UPDATE logs SET hidden = 0 WHERE id = ?1", params![log])?;
            if st.members.contains(me) || st.owner == *me {
                tx.execute("UPDATE logs SET gone = 0 WHERE id = ?1 AND deleted = 0", params![log])?;
                changes.me = Some(true);
            }
        }
        _ => {}
    }
    // El dueño de ahora y quién lo era en cada evento.
    let old_owner: Option<Id32> = tx.query_row("SELECT owner FROM logs WHERE id = ?1", params![log], |r| r.get(0))?;
    if old_owner != Some(st.owner) {
        tx.execute("UPDATE logs SET owner = ?1 WHERE id = ?2", params![st.owner, log])?;
        changes.owner = Some(st.owner);
    }
    let old_owners: BTreeSet<(Id32, AuthorId, i64, i64)> = {
        let mut q = tx.prepare_cached("SELECT person, author, from_seq, to_seq FROM owner_at WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, AuthorId(r.get(1)?), r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let new_owners = owner_spans(&st.turns);
    if old_owners != new_owners {
        tx.execute("DELETE FROM owner_at WHERE log = ?1", params![log])?;
        for (person, author, from, to) in &new_owners {
            tx.execute(
                "INSERT INTO owner_at(log, person, author, from_seq, to_seq) VALUES(?1, ?2, ?3, ?4, ?5)",
                params![log, person, author.0, from, to],
            )?;
        }
        // Cambia muy poco (al ceder): se rehace todo el contenido.
        if !old_owners.is_empty() {
            redo.extend(content::keys_of_log(tx, log)?);
        }
    }
    for new in st.members.difference(&old) {
        if new != me {
            changes.joined.push(*new);
        }
        ensure_peer(tx, new)?;
        tx.execute("INSERT OR IGNORE INTO members(log, member) VALUES(?1, ?2)", params![log, new])?;
    }
    // Quien fue expulsado o vetado deja de esperar, aunque ya no estuviera.
    for (person, t) in &st.times {
        if t.kick.is_some() && !st.members.contains(person) {
            drop_waiting(tx, log, person)?;
        }
    }
    // Hasta dónde cuenta lo de cada autor: rehago lo que pasa a contar o
    // deja de hacerlo.
    tx.execute("DELETE FROM reach WHERE log = ?1", params![log])?;
    tx.execute("DELETE FROM kept WHERE log = ?1", params![log])?;
    for (person, keep) in &st.keeps {
        tx.execute(
            "INSERT INTO kept(log, person, before_ts) VALUES(?1, ?2, ?3)",
            params![log, person, keep.ts.min(i64::MAX as u64) as i64],
        )?;
    }
    for (person, cut) in &st.cuts {
        for (author, upto) in cut {
            // Lo que conocía quien la sacó incluye a otros: solo cuentan sus
            // autores.
            if person_of(tx, author)? != *person {
                continue;
            }
            tx.execute(
                "INSERT INTO reach(log, author, upto) VALUES(?1, ?2, ?3)",
                params![log, author.0, (*upto).min(i64::MAX as u64) as i64],
            )?;
        }
    }
    {
        // De quien está fuera por una orden sin lista cuenta lo de antes de
        // una hora, no de un número: si cambia algo suyo se rehace todo lo
        // suyo.
        let mut whole: BTreeSet<Id32> = BTreeSet::new();
        for person in old_kept.keys().chain(st.keeps.keys()) {
            if old_kept.get(person).copied() != st.keeps.get(person).map(|k| k.ts) {
                whole.insert(*person);
            }
        }
        let authors: Vec<AuthorId> = {
            let mut q = tx.prepare_cached("SELECT DISTINCT author FROM events WHERE log = ?1")?;
            q.query_map(params![log], |r| Ok(AuthorId(r.get(0)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for author in authors {
            let person = person_of(tx, &author)?;
            let before = if old.contains(&person) {
                u64::MAX
            } else {
                old_reach.get(&author).copied().unwrap_or(0)
            };
            let after = if person == st.owner || st.members.contains(&person) {
                u64::MAX
            } else {
                st.cuts.get(&person).and_then(|c| c.get(&author)).copied().unwrap_or(0)
            };
            if before != after {
                if old_kept.contains_key(&person) || st.keeps.contains_key(&person) {
                    whole.insert(person);
                } else {
                    redo.extend(content::keys_of_range(tx, log, &author, before.min(after), before.max(after))?);
                }
            }
        }
        for person in &whole {
            redo.extend(content::keys_of_person(tx, log, person, None)?);
        }
    }
    tx.execute("DELETE FROM admins WHERE log = ?1", params![log])?;
    for admin in &st.admins {
        tx.execute("INSERT INTO admins(log, member) VALUES(?1, ?2)", params![log, admin])?;
    }
    // Lo que depende de si su autor era administrador al escribirlo.
    let old_spans: BTreeSet<(Id32, AuthorId, u64, bool)> = {
        let mut q = tx.prepare_cached("SELECT person, author, from_seq, admin FROM admin_at WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, AuthorId(r.get(1)?), r.get::<_, i64>(2)? as u64, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let new_spans = st.admin_spans().clone();
    if old_spans != new_spans {
        tx.execute("DELETE FROM admin_at WHERE log = ?1", params![log])?;
        for (person, author, from, admin) in &new_spans {
            tx.execute(
                "INSERT INTO admin_at(log, person, author, from_seq, admin) VALUES(?1, ?2, ?3, ?4, ?5)",
                params![log, person, author.0, (*from).min(i64::MAX as u64) as i64, admin],
            )?;
        }
        let changed: BTreeSet<Id32> = old_spans.symmetric_difference(&new_spans).map(|s| s.0).collect();
        for person in changed {
            redo.extend(content::keys_of_person(tx, log, &person, Some(content::KIND_ADMIN))?);
            redo.extend(content::keys_of_person(tx, log, &person, Some(content::KIND_FILE))?);
        }
    }

    tx.execute("DELETE FROM member_times WHERE log = ?1", params![log])?;
    for (person, t) in &st.times {
        ensure_peer(tx, person)?;
        tx.execute(
            "INSERT INTO member_times(log, member, added, gone, ban, unban, kick)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![log, person, t.added as i64, t.gone as i64, t.ban as i64, t.unban as i64, t.kick],
        )?;
    }
    // Canales. Lo que había en uno que deja de valer se va.
    let old: HashMap<ChannelId, bool> = {
        let mut q = tx.prepare_cached("SELECT id, deleted FROM channels WHERE log = ?1")?;
        q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (id, was_deleted) in &old {
        let now_deleted = st.channels.get(id).is_none_or(|c| c.deleted);
        // Lo suyo se esconde rehaciéndolo con el canal ya sin valer: los
        // eventos siguen guardados, y sale otra vez si vuelve a valer.
        if now_deleted && !was_deleted {
            redo.extend(content::keys_of_channel(tx, log, id)?);
            changes.channels_gone.push(*id);
        }
        // Ninguna creación vale: como si no hubiera llegado. Lo que se
        // escriba en él espera, por si vuelve a valer.
        if !st.channels.contains_key(id) {
            tx.execute("DELETE FROM channels WHERE log = ?1 AND id = ?2", params![log, id])?;
        }
    }
    for (id, c) in &st.channels {
        // Lo escrito en un canal que vuelve a valer sale otra vez.
        if !c.deleted && old.get(id).is_none_or(|was_deleted| *was_deleted) {
            redo.extend(content::keys_of_channel(tx, log, id)?);
            changes.channels_new = true;
        }
        tx.execute(
            "INSERT INTO channels(log, id, name, created, kind, video, pos, deleted)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(log, id) DO UPDATE SET name = excluded.name, created = excluded.created,
                 kind = excluded.kind, video = excluded.video, pos = excluded.pos,
                 deleted = excluded.deleted",
            params![log, id, c.name, c.created as i64, c.kind, c.video, c.pos, c.deleted],
        )?;
    }
    tx.execute("DELETE FROM file_limits WHERE log = ?1", params![log])?;
    for (at, bytes) in &st.file_limits {
        tx.execute(
            "INSERT INTO file_limits(log, at, bytes) VALUES(?1, ?2, ?3)",
            params![log, *at as i64, *bytes as i64],
        )?;
    }
    tx.execute("DELETE FROM file_policies WHERE log = ?1", params![log])?;
    for (at, open) in &st.file_policies {
        tx.execute(
            "INSERT INTO file_policies(log, at, open) VALUES(?1, ?2, ?3)",
            params![log, *at as i64, open],
        )?;
    }
    tx.execute("DELETE FROM mutes WHERE log = ?1", params![log])?;
    for ((member, at), until) in &st.mutes {
        tx.execute(
            "INSERT INTO mutes(log, member, at, until) VALUES(?1, ?2, ?3, ?4)",
            params![log, member, (*at).min(i64::MAX as u64) as i64, *until as i64],
        )?;
    }
    // Lo de quien gana o pierde un silencio se rehace.
    let new_mutes: BTreeSet<(Id32, i64, i64)> = st
        .mutes
        .iter()
        .map(|((m, at), until)| (*m, (*at).min(i64::MAX as u64) as i64, *until as i64))
        .collect();
    let muted: BTreeSet<Id32> = old_mutes.symmetric_difference(&new_mutes).map(|(m, _, _)| *m).collect();
    for person in muted {
        redo.extend(content::keys_of_person(tx, log, &person, None)?);
    }
    let new_files: (Vec<(i64, i64)>, Vec<(i64, bool)>) = (
        st.file_limits.iter().map(|(at, b)| (*at as i64, *b as i64)).collect(),
        st.file_policies.iter().map(|(at, o)| (*at as i64, *o)).collect(),
    );
    if new_files != old_files {
        redo.extend(content::keys_of_kind(tx, log, content::KIND_FILE)?);
    }
    tx.execute("DELETE FROM handle_fixes WHERE log = ?1", params![log])?;
    for (member, (handle, ts)) in &st.handles {
        tx.execute(
            "INSERT INTO handle_fixes(log, member, handle, ts) VALUES(?1, ?2, ?3, ?4)",
            params![log, member, handle, *ts as i64],
        )?;
    }
    tx.execute("DELETE FROM removed WHERE log = ?1", params![log])?;
    for (message, by_owner) in &st.removed {
        tx.execute(
            "INSERT INTO removed(log, message, by_owner) VALUES(?1, ?2, ?3)",
            params![log, message, by_owner],
        )?;
        if old_removed.get(message) != Some(by_owner) {
            redo.insert(content::message_key(message));
        }
    }
    for message in old_removed.keys().filter(|m| !st.removed.contains_key(*m)) {
        redo.insert(content::message_key(message));
    }
    if !redo.is_empty() {
        let redo: Vec<content::Key> = redo.into_iter().collect();
        content::rederive_many(tx, log, &redo)?;
    }
    Ok(changes)
}

fn mark_caught_up(db: &Connection, log: &Id32) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO meta(key, value) VALUES('caught:' || hex(?1), X'31')",
        params![log],
    )?;
    Ok(())
}

fn caught_up(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM meta WHERE key = 'caught:' || hex(?1)")?
        .exists(params![log])?)
}

/// Quién cuenta ahora entero en un servidor, como condición de SQL sobre
/// una persona `{p}`, con el servidor en `?1`: la dueña, los miembros y
/// quien está fuera por una expulsión sin lista.
fn counting_sql(p: &str) -> String {
    format!(
        "({p} = (SELECT owner FROM logs WHERE id = ?1)
          OR {p} IN (SELECT member FROM members WHERE log = ?1)
          OR {p} IN (SELECT person FROM kept WHERE log = ?1))"
    )
}

/// Si lo de `person` cuenta ahora entero: es la dueña, es miembro o está
/// fuera por una expulsión sin lista.
fn counts_now(db: &Connection, log: &Id32, person: &Id32, info: &LogInfo) -> Result<bool> {
    if info.owner.as_ref() == Some(person) || is_member(db, log, person)? {
        return Ok(true);
    }
    Ok(db
        .prepare_cached("SELECT 1 FROM kept WHERE log = ?1 AND person = ?2")?
        .exists(params![log, person])?)
}

/// Si alguien ha tenido un alta en ese servidor que pueda valer: lo suyo se
/// guarda (con tope si ya no cuenta, ver `beyond_limit`) y cuenta o no
/// según las órdenes. Vale un alta firmada por quien cuenta ahora, o citada
/// en la lista de alguien que cuenta ahora. Un alta cualquiera no: un
/// expulsado podría firmar mil para identidades inventadas.
fn ever_added(db: &Connection, log: &Id32, person: &Id32, info: &LogInfo) -> Result<bool> {
    if counts_now(db, log, person, info)? {
        return Ok(true);
    }
    let sql = format!(
        "SELECT 1 FROM orders o LEFT JOIN authors a ON a.author = o.author
         WHERE o.log = ?1 AND o.added = ?2
           AND ({signer}
                OR EXISTS(SELECT 1 FROM known k LEFT JOIN authors ka ON ka.author = k.signer
                          WHERE k.log = ?1 AND k.author = o.author AND k.upto >= o.seq
                            AND {citer}))
         LIMIT 1",
        signer = counting_sql("COALESCE(a.person, o.author)"),
        citer = counting_sql("COALESCE(ka.person, k.signer)"),
    );
    Ok(db.prepare_cached(&sql)?.exists(params![log, person])?)
}

/// Cuántos números más allá de lo que se sabe se guardan de quien ahora no
/// cuenta. Da para lo que escribió mientras le llegaba la expulsión, y no
/// para llenar el almacenamiento de nadie.
const BEYOND: u64 = 64;

/// Si el número `seq` de `author` (de `person`) pasa de lo que se guarda.
/// De quien cuenta ahora se guarda todo. De quien consta que salió
/// (expulsado, vetado o que se fue), hasta el mayor de: su corte, o lo más
/// alto que cita de ese autor la lista de alguien que cuenta (lo citado
/// puede llegar tarde); más `BEYOND`. Lo demás no se guarda y se vuelve a
/// pedir si algún día cuenta.
///
/// De quien no consta que saliera no hay tope: puede ser un alta que aún no
/// se ha calculado, porque en una tanda las órdenes se recalculan al final.
/// Si no, al entrar en un servidor solo se guardarían 64 eventos de cada
/// miembro en la primera tanda. Lo suyo pasa además por `ever_added`.
///
/// Lo más alto que ya tengo de ese autor no sube el tope: con cada evento
/// guardado subiría uno, y no habría tope.
fn beyond_limit(
    db: &Connection,
    log: &Id32,
    person: &Id32,
    author: &AuthorId,
    seq: u64,
    info: &LogInfo,
) -> Result<bool> {
    if counts_now(db, log, person, info)? {
        return Ok(false);
    }
    let out = db
        .prepare_cached("SELECT 1 FROM member_times WHERE log = ?1 AND member = ?2 AND gone > 0")?
        .exists(params![log, person])?;
    if !out {
        return Ok(false);
    }
    let reach: i64 = db
        .prepare_cached("SELECT COALESCE(MAX(upto), 0) FROM reach WHERE log = ?1 AND author = ?2")?
        .query_row(params![log, author.0], |r| r.get(0))?;
    let sql = format!(
        "SELECT COALESCE(MAX(k.upto), 0) FROM known k LEFT JOIN authors a ON a.author = k.signer
         WHERE k.log = ?1 AND k.author = ?2 AND {}",
        counting_sql("COALESCE(a.person, k.signer)"),
    );
    let cited: i64 = db.prepare_cached(&sql)?.query_row(params![log, author.0], |r| r.get(0))?;
    let limit = (reach.max(cited).max(0) as u64).saturating_add(BEYOND);
    Ok(seq > limit)
}

/// Hasta qué número de `author` puede citar una lista mía, si es de alguien
/// que está fuera: lo suyo que cuenta y, si se fue por su pie, su salida.
/// `None` si no hay tope. Lo que firmó después se guarda pero no cuenta, y
/// citarlo haría que contara: las listas de un mismo autor se acumulan, así
/// que vale para todas mis órdenes y no solo para las que son sobre esa
/// persona.
fn counted_upto(db: &Connection, log: &Id32, author: &AuthorId, info: &LogInfo) -> Result<Option<u64>> {
    let person = person_of(db, author)?;
    if counts_now(db, log, &person, info)? {
        return Ok(None);
    }
    let out = db
        .prepare_cached("SELECT 1 FROM member_times WHERE log = ?1 AND member = ?2 AND gone > 0")?
        .exists(params![log, person])?;
    if !out {
        return Ok(None);
    }
    let reach: i64 = db
        .prepare_cached("SELECT COALESCE(MAX(upto), 0) FROM reach WHERE log = ?1 AND author = ?2")?
        .query_row(params![log, author.0], |r| r.get(0))?;
    let next: Option<Vec<u8>> = db
        .prepare_cached("SELECT body FROM events WHERE log = ?1 AND author = ?2 AND seq = ?3")?
        .query_row(params![log, author.0, reach + 1], |r| r.get(0))
        .optional()?;
    let left = next.and_then(|b| decode_body(&b)).is_some_and(|b| matches!(b.payload, Payload::MemberLeave));
    Ok(Some(reach.max(0) as u64 + u64::from(left)))
}

/// Lo que el dueño tiene que firmar en un servidor: un sello de lo que deja
/// a alguien fuera sin lista (`Payload::MemberSeal`), y un cese para quien
/// fue administrador, tuvo una de esas expulsiones y ha vuelto a entrar
/// (decisión de Alvaro, 21-12-2026). El cese solo conoce lo que firmó antes
/// de la expulsión (`build_known`).
fn stale_payloads(st: orders::State) -> Vec<Payload> {
    let mut out: Vec<Payload> = st.stale.into_values().collect();
    // Marcado como automático: pierde ante un nombramiento del dueño a la
    // vez desde otro equipo suyo (`rank_of_role`). El cese solo conoce lo de
    // antes por su lista (`build_known`).
    for member in st.stale_roles.into_keys() {
        out.push(Payload::MemberRole { member, admin: false, seq: orders::AUTO_CEASE });
    }
    out
}

/// Llena `orders` y `known` con los eventos de una base anterior a este
/// paso, y calcula cada servidor una vez. Dice si quedaron todos listos.
fn fill_orders(db: &Connection, me: &Id32) -> Result<bool> {
    const FLAG: &str = "orders_filled";
    let done: bool = db
        .query_row("SELECT value = X'31' FROM meta WHERE key = ?1", params![FLAG], |r| r.get(0))
        .optional()?
        .unwrap_or(false);
    if done {
        return Ok(true);
    }
    let servers: Vec<Id32> = {
        let mut q = db.prepare("SELECT id FROM logs WHERE kind = ?1")?;
        q.query_map(params![KIND_SERVER], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    // Cada servidor en su transacción y con su marca: si uno falla, se
    // apunta y se sigue; se reintenta al volver a abrir.
    let mut all = true;
    for log in &servers {
        if let Err(e) = fill_orders_of(db, log, me) {
            warn!("no se pudieron preparar las órdenes de {}: {e}", hex(log));
            all = false;
        }
    }
    if all {
        let tx = db.unchecked_transaction()?;
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, X'31')", params![FLAG])?;
        tx.execute("DELETE FROM orders_found", [])?;
        tx.execute("DELETE FROM meta WHERE key = ?1", params![content::ORDERS_FOUND])?;
        tx.commit()?;
    }
    Ok(all)
}

/// Las órdenes de un servidor de antes del paso 1, a su tabla. Recorre los
/// eventos de uno en uno, sin firmas, para no cargarlos todos en memoria.
fn fill_orders_of(db: &Connection, log: &Id32, me: &Id32) -> Result<()> {
    let key = format!("orders_filled:{}", hex(log));
    let done = db.prepare_cached("SELECT 1 FROM meta WHERE key = ?1")?.exists(params![key])?;
    if done {
        return Ok(());
    }
    let tx = db.unchecked_transaction()?;
    // Los tenía de antes, con un solo equipo: ya estaba al día.
    mark_caught_up(&tx, log)?;
    {
        // Si ya se sabe cuáles son, solo esos; si no, se miran todos.
        let found = tx
            .prepare(
                "SELECT 1 FROM meta f JOIN meta t ON t.key = 'targets_filled' AND t.value = X'31'
                 WHERE f.key = ?1",
            )?
            .exists(params![content::ORDERS_FOUND])?;
        let mut q = tx.prepare(if found {
            "SELECT e.n, e.id, e.body FROM orders_found f CROSS JOIN events e ON e.n = f.n
             WHERE f.log = ?1 AND NOT EXISTS(SELECT 1 FROM orders o WHERE o.n = e.n)
             ORDER BY f.n"
        } else {
            "SELECT n, id, body FROM events e
             WHERE log = ?1 AND NOT EXISTS(SELECT 1 FROM orders o WHERE o.n = e.n)
             ORDER BY n"
        })?;
        let mut rows = q.query(params![log])?;
        while let Some(r) = rows.next()? {
            let (n, id, body): (i64, Id32, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let Some(b) = decode_body(&body) else { continue };
            if !is_order(&b.payload) {
                continue;
            }
            let known = known_of(&body);
            let added = match &b.payload {
                Payload::MemberAdd { member } => Some(*member),
                _ => None,
            };
            tx.execute(
                "INSERT INTO orders(n, log, author, seq, list, added) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![n, log, b.author.0, b.seq as i64, known.is_some(), added],
            )?;
            if let Some(known) = known {
                let ev = Event::stored(id, b, SignedEvent { body: Vec::new(), sig: Vec::new(), pq_sig: Vec::new() });
                store_known(&tx, &ev, &known)?;
            }
        }
    }
    recompute(&tx, log, me)?;
    tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, X'31')", params![key])?;
    tx.commit()?;
    Ok(())
}

/// `defer`: si las órdenes se recalculan al acabar la tanda, no ya.
fn ingest_tx(
    tx: &Transaction,
    ev: &Event,
    me: &Id32,
    now: u64,
    full: &mut bool,
    defer: bool,
) -> Result<Ingest> {
    let b = &ev.body;
    let author = ev.person();
    let mut new_log = false;

    if ev.by.is_none() && !has_first(tx, &author)? {
        // O esa cuenta no tiene primer equipo, o aún no sé si sigue siendo
        // suyo.
        return Ok(if named_after_device(tx, &author)? {
            Ingest::NotReady
        } else {
            Ingest::Rejected
        });
    }

    // De un equipo dado de baja solo entra lo que su persona dio por bueno,
    // diga la hora que diga. Va lo primero: tampoco crea nada.
    match cut_of(tx, &author, &ev.device(), &b.log)? {
        Cut::Live => {}
        _ if b.seq <= max_seq(tx, &b.log, &b.author)? => return Ok(Ingest::Duplicate),
        Cut::Unknown => return Ok(Ingest::NotReady),
        Cut::At(last) if b.seq > last => return Ok(Ingest::Rejected),
        Cut::At(last) => {
            let vouched = tx
                .prepare_cached("SELECT 1 FROM vouched WHERE id = ?1")?
                .exists(params![ev.id])?;
            if !vouched {
                return Ok(Ingest::Held { last });
            }
        }
    }

    let info = match log_info(tx, &b.log)? {
        Some(info) => info,
        None => match &b.payload {
            // Un servidor nuevo: lo creo yo, o me han invitado a él.
            Payload::ServerCreate { name, nonce }
                if b.seq == 1
                    && valid_name(name)
                    && server_log_id(&author, nonce) == b.log
                    && (&author == me || has_pending_join(tx, &b.log)?) =>
            {
                ensure_peer(tx, &author)?;
                tx.execute(
                    "INSERT INTO logs(id, kind, name, owner, created) VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![b.log, KIND_SERVER, name, author, now as i64],
                )?;
                tx.execute(
                    "INSERT INTO members(log, member) VALUES(?1, ?2)",
                    params![b.log, author],
                )?;
                tx.execute("DELETE FROM pending_joins WHERE log = ?1", params![b.log])?;
                tx.execute("DELETE FROM join_via WHERE log = ?1", params![b.log])?;
                // Quien lo crea lo tiene todo.
                if ev.device().0 == *me || ev.by.is_some_and(|by| by.person == *me) && &author == me {
                    mark_caught_up(tx, &b.log)?;
                }
                new_log = true;
                LogInfo {
                    is_server: true,
                    owner: Some(author),
                    peer: None,
                }
            }
            // Alguien me escribe por primera vez.
            Payload::Message { .. } | Payload::Sealed { .. } | Payload::Unknown
                if &author != me && dm_log_id(me, &author) == b.log =>
            {
                create_dm(tx, &b.log, &author, now)?;
                // Hasta que abra su chat, es alguien nuevo que me ha escrito.
                tx.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('new:' || hex(?1), X'31')",
                    params![b.log],
                )?;
                new_log = true;
                LogInfo {
                    is_server: false,
                    owner: None,
                    peer: Some(author),
                }
            }
            _ => return Ok(Ingest::Rejected),
        },
    };

    // De un servidor eliminado no quiero nada más. Del que he quedado fuera
    // sí: lo que llegue puede volver a dejarme dentro.
    if &author != me && info.is_server && log_deleted(tx, &b.log)? {
        return Ok(Ingest::Rejected);
    }

    let have = max_seq(tx, &b.log, &b.author)?;
    if b.seq <= have {
        return Ok(Ingest::Duplicate);
    }
    if b.seq > have + 1 {
        return Ok(Ingest::NotReady);
    }
    // De quien ya no cuenta en un servidor, solo hasta su tope, órdenes y
    // contenido: lo demás no se guarda y se vuelve a pedir si algún día
    // cuenta. Va aquí, antes de guardar, y no en `apply_event`, que también
    // rehace lo ya guardado.
    if info.is_server && !new_log && beyond_limit(tx, &b.log, &author, &b.author, b.seq, &info)? {
        return Ok(Ingest::NotReady);
    }

    // A partir de aquí el evento se guarda (para que la secuencia del autor
    // avance) aunque su contenido resulte no ser válido; en ese caso
    // simplemente no tiene efecto. Se guarda ya, para que su contenido
    // pueda apuntar qué cambia; si al final no se guarda, quien llama no
    // confirma la transacción.
    let prev = chain_at(tx, &b.log, &b.author, b.seq - 1)?.unwrap_or([0; 32]);
    let chain = chain_next(&prev, &ev.id);
    tx.execute(
        "INSERT INTO events(id, log, author, seq, body, sig, pq_sig)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            ev.id,
            b.log,
            b.author.0,
            b.seq as i64,
            ev.raw.body,
            ev.raw.sig,
            ev.raw.pq_sig,
        ],
    )?;
    let n = tx.last_insert_rowid();
    tx.prepare_cached("INSERT INTO arrivals(n, chain, llegada) VALUES(?1, ?2, ?3)")?
        .execute(params![n, chain, now.min(i64::MAX as u64) as i64])?;
    // De quién es este equipo, antes de nada: lo que se rehaga al aplicarlo
    // ya tiene que contarlo como suyo.
    if let Some(by) = &ev.by {
        tx.execute(
            "INSERT OR IGNORE INTO authors(author, person, device) VALUES(?1, ?2, ?3)",
            params![b.author.0, by.person, by.device.0],
        )?;
    }
    let (mut effective, step) = match apply_event(tx, ev, &info, new_log, me, n, now)? {
        Effect::Go { effective, step } => (effective, step),
        Effect::Stop(out) => return Ok(out),
    };

    let mut content = None;
    let mut pending = None;
    let mut due = None;
    let mut channel = None;
    let mut unknown = false;
    match step {
        Some(Step::Done {
            effective: e,
            content: c,
        }) => {
            effective = e;
            content = c;
        }
        Some(Step::Pending(epoch)) => pending = Some(epoch),
        // Lo que espera a su hora tiene tope por autor: lo que no cabe no se
        // guarda, y se vuelve a pedir cuando se haga sitio.
        Some(Step::Early(at)) => {
            if early_full(tx, &b.log, &b.author)? {
                *full = true;
                return Ok(Ingest::NotReady);
            }
            pending = Some(None);
            due = Some(at);
        }
        Some(Step::Unknown) => unknown = true,
        // Aún no tengo el canal: se guarda y espera, para no frenar lo que
        // venga detrás de ese autor. Quizá no llegue nunca (lo creó alguien
        // ya cesado); entonces espera hasta que expulsen a quien lo escribió.
        Some(Step::NotReady(waits)) if info.is_server => {
            pending = Some(None);
            channel = waits;
        }
        // No cabe en la espera: no se guarda, como antes de que existiera.
        Some(Step::Full(_)) => {
            *full = true;
            return Ok(Ingest::NotReady);
        }
        Some(Step::NotReady(_)) | None => {}
    }

    // Quien dijo conocer este número con otra huella tiene otra historia de
    // este autor, o miente.
    tx.execute(
        "INSERT OR IGNORE INTO forks(log, author, signer)
         SELECT log, author, signer FROM known
         WHERE log = ?1 AND author = ?2 AND upto = ?3 AND chain != ?4",
        params![b.log, b.author.0, b.seq as i64, chain],
    )?;
    let mut changes = None;
    let mut deferred = false;
    // Si completa algo que citaba una orden, esa orden conoce más.
    let cited = info.is_server
        && tx
            .prepare_cached("SELECT 1 FROM known WHERE log = ?1 AND author = ?2 AND upto = ?3 AND chain = ?4")?
            .exists(params![b.log, b.author.0, b.seq as i64, chain])?;
    if info.is_server && is_order(&b.payload) {
        let known = known_of(&ev.raw.body);
        let added = match &b.payload {
            Payload::MemberAdd { member } => Some(*member),
            _ => None,
        };
        tx.execute(
            "INSERT INTO orders(n, log, author, seq, list, added) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![n, b.log, b.author.0, b.seq as i64, known.is_some(), added],
        )?;
        if let Some(known) = known {
            store_known(tx, ev, &known)?;
        }
        // La de quien nunca ha entrado se guarda, pero no cambia nada: no se
        // recalcula. Su alta, si llega, es otra orden y recalcula por su
        // cuenta. A quien entró alguna vez no se le aplica: aunque ahora no
        // cuente, su orden puede valer cuando cambie lo que le dejó fuera.
        let counts = new_log
            || cited
            || matches!(b.payload, Payload::ServerCreate { .. })
            || ever_admitted(tx, &b.log, &author)?;
        let (changed, valid) = if defer && !new_log {
            deferred = true;
            (None, HashSet::new())
        } else if !counts {
            (None, HashSet::new())
        } else {
            recompute(tx, &b.log, me)?
        };
        let changed = changed.inspect(|c| changes = Some(c.clone())).is_some();
        // Lo que siempre se aplica al valer, aunque deje lo mismo.
        let always = matches!(
            b.payload,
            Payload::ServerRename { .. }
                | Payload::ServerIcon { .. }
                | Payload::ServerDescribe { .. }
                | Payload::ServerHost { .. }
                | Payload::ServerFileLimit { .. }
                | Payload::ServerFilePolicy { .. }
                | Payload::ServerDelete
                | Payload::MemberBan { .. }
        );
        effective = new_log || (valid.contains(&n) && (changed || always));
    } else if info.is_server {
        if cited {
            if defer {
                deferred = true;
            } else {
                changes = recompute(tx, &b.log, me)?.0;
            }
        }
    }
    if let Some(epoch) = pending {
        tx.execute(
            "INSERT INTO pending(n, log, epoch, due) VALUES(?1, ?2, ?3, ?4)",
            params![n, b.log, epoch, due.map(sql_time)],
        )?;
    }
    // Queda apuntado con ella: si la página se cierra antes de acabar la
    // tanda, se recalcula al abrir (`finish_batches`).
    if deferred {
        tx.prepare_cached("INSERT OR IGNORE INTO meta(key, value) VALUES('recalc:' || hex(?1), ?1)")?
            .execute(params![b.log])?;
    }
    if let Some(channel) = channel {
        wait_for_channel(tx, n, &b.log, &channel)?;
    }
    if unknown {
        tx.execute(
            "INSERT INTO unknown(n, log) VALUES(?1, ?2)",
            params![n, b.log],
        )?;
    }

    Ok(Ingest::Applied(Applied {
        new_log,
        effective,
        content,
        pending_epoch: pending.flatten(),
        unknown,
        new_epoch: None,
        changes: changes.map(Box::new),
        deferred,
        n,
    }))
}

/// Resultado de aplicar la parte estructural de un evento.
enum Effect {
    /// El evento no se guarda.
    Stop(Ingest),
    Go {
        effective: bool,
        step: Option<Step>,
    },
}

/// Si es una orden sobre el servidor, del dueño o de un administrador.
fn rules(payload: &Payload) -> bool {
    matches!(
        payload,
        Payload::ChannelCreate { .. }
            | Payload::VoiceChannelCreate { .. }
            | Payload::ChannelVideo { .. }
            | Payload::ChannelRename { .. }
            | Payload::ChannelOrder { .. }
            | Payload::ChannelDelete { .. }
            | Payload::InvitePolicy { .. }
            | Payload::MessageRemove { .. }
            | Payload::MemberMute { .. }
            | Payload::MemberRemove { .. }
            | Payload::MemberBan { .. }
            | Payload::MemberSeal { .. }
            | Payload::MemberRole { .. }
            | Payload::MemberHandle { .. }
            | Payload::ServerRename { .. }
            | Payload::ServerIcon { .. }
            | Payload::ServerDescribe { .. }
            | Payload::ServerHost { .. }
            | Payload::ServerFileLimit { .. }
            | Payload::ServerFilePolicy { .. }
            | Payload::ServerDelete
            | Payload::OwnerRoot { .. }
            | Payload::OwnerOffer { .. }
            | Payload::OwnerAnswer { .. }
            | Payload::ServerAct { .. }
    )
}

/// Aplica un evento a su registro, sin guardarlo todavía.
fn apply_event(
    tx: &Transaction,
    ev: &Event,
    info: &LogInfo,
    new_log: bool,
    me: &Id32,
    n: i64,
    now: u64,
) -> Result<Effect> {
    let b = &ev.body;
    // Los permisos son de la persona, firme con el equipo que firme.
    let author = ev.person();
    let step;
    if info.is_server {
        if is_order(&b.payload) {
            // Lo que vale lo deciden todas las órdenes juntas, al guardarla.
            // Aquí solo se descarta lo de quien nunca ha estado dentro.
            if !new_log && !ever_added(tx, &b.log, &author, info)? {
                return Ok(Effect::Stop(Ingest::NotReady));
            }
            return Ok(Effect::Go { effective: new_log, step: None });
        }
        // Lo de quien ha estado dentro se guarda, y cuenta o no según las
        // órdenes: si vuelve, cuenta todo. De quien ahora no cuenta, solo
        // hasta su tope (`beyond_limit`, en `ingest_tx`).
        if !ever_added(tx, &b.log, &author, info)? {
            return Ok(Effect::Stop(Ingest::NotReady));
        }
        step = Some(content_step(tx, ev, n, true, now)?);
    } else {
        if &author != me && info.peer != Some(author) {
            return Ok(Effect::Stop(Ingest::Rejected));
        }
        step = Some(content_step(tx, ev, n, false, now)?);
    }

    Ok(Effect::Go { effective: false, step })
}

/// Esconde un servidor del que ya no soy miembro. Se deshace si vuelvo a
/// estar dentro, así que los borradores se quedan: mientras tanto no se ven.
fn leave_log(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute("UPDATE logs SET gone = 1 WHERE id = ?1", params![log])?;
    Ok(())
}

/// Quita lo que tenía a medio escribir en una conversación o servidor.
fn drop_drafts(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute("DELETE FROM drafts WHERE log = ?1", params![log])?;
    Ok(())
}

/// Si consta que el sitio de un borrador ya no está: salí del servidor o lo
/// quité de mi lista, se eliminó el canal, o no existe aquello de lo que
/// cuelga. De una conversación que aún no ha empezado no consta nada.
fn draft_place_gone(db: &Connection, place: &DraftPlace) -> Result<bool> {
    let Some(log) = &place.log else {
        return Ok(false);
    };
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM logs WHERE id = ?1 AND gone != 0)
             OR EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(?1))
             OR EXISTS(SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted != 0)
             OR (?3 IS NOT NULL
                 AND NOT EXISTS(SELECT 1 FROM messages WHERE id = ?3 AND log = ?1)
                 AND NOT EXISTS(SELECT 1 FROM tasks WHERE id = ?3 AND log = ?1)
                 AND NOT EXISTS(SELECT 1 FROM wiki WHERE id = ?3 AND log = ?1))",
        params![log, place.channel, place.thread],
        |r| r.get(0),
    )?)
}

/// Si `person` era administradora al firmar su número `seq` desde `author`.
/// Las filas de `owner_at` de unos turnos.
fn owner_spans(turns: &[orders::Turn]) -> BTreeSet<(Id32, AuthorId, i64, i64)> {
    let big = |n: u64| n.min(i64::MAX as u64) as i64;
    let mut out = BTreeSet::new();
    for t in turns {
        match (&t.start, &t.end) {
            (None, None) => {
                out.insert((t.owner, AuthorId([0; 32]), 1, i64::MAX));
            }
            (None, Some(end)) => {
                for (author, upto) in end {
                    out.insert((t.owner, *author, 1, big(*upto)));
                }
            }
            (Some(start), end) => {
                for (author, from) in start {
                    let to = match end {
                        None => i64::MAX,
                        Some(end) => match end.get(author) {
                            Some(upto) => big(*upto),
                            None => continue,
                        },
                    };
                    if big(*from) <= to {
                        out.insert((t.owner, *author, big(*from), to));
                    }
                }
            }
        }
    }
    out
}

/// Si `person` era dueña al firmar su número `seq` desde `author`. Sin
/// filas (bases de antes de calcularlas), el dueño de ahora.
pub(crate) fn owner_at(db: &Connection, log: &Id32, person: &Id32, author: &AuthorId, seq: u64) -> Result<bool> {
    let seq = seq.min(i64::MAX as u64) as i64;
    let row = db
        .prepare_cached(
            "SELECT 1 FROM owner_at WHERE log = ?1 AND person = ?2 AND author IN (?3, ?4)
             AND from_seq <= ?5 AND to_seq >= ?5",
        )?
        .exists(params![log, person, author.0, [0u8; 32], seq])?;
    if row {
        return Ok(true);
    }
    let any = db.prepare_cached("SELECT 1 FROM owner_at WHERE log = ?1")?.exists(params![log])?;
    if any {
        return Ok(false);
    }
    Ok(db
        .prepare_cached("SELECT 1 FROM logs WHERE id = ?1 AND owner = ?2")?
        .exists(params![log, person])?)
}

fn admin_at(db: &Connection, log: &Id32, person: &Id32, author: &AuthorId, seq: u64) -> Result<bool> {
    let own: Option<bool> = db
        .prepare_cached(
            "SELECT admin FROM admin_at WHERE log = ?1 AND person = ?2 AND author = ?3 AND from_seq <= ?4
             ORDER BY from_seq DESC LIMIT 1",
        )?
        .query_row(params![log, person, author.0, seq.min(i64::MAX as u64) as i64], |r| r.get(0))
        .optional()?;
    if let Some(admin) = own {
        return Ok(admin);
    }
    Ok(db
        .prepare_cached("SELECT admin FROM admin_at WHERE log = ?1 AND person = ?2 AND author = ?3")?
        .query_row(params![log, person, [0u8; 32]], |r| r.get(0))
        .optional()?
        .unwrap_or(false))
}

fn is_admin(db: &Connection, log: &Id32, id: &Id32) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM admins WHERE log = ?1 AND member = ?2")?
        .exists(params![log, id])?)
}

fn message_exists(db: &Connection, log: &Id32, id: &Id32) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM messages WHERE id = ?1 AND log = ?2")?.exists(params![id, log])?)
}

fn log_deleted(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .query_row("SELECT deleted FROM logs WHERE id = ?1", params![log], |r| r.get::<_, i64>(0))
        .optional()?
        .unwrap_or(0)
        != 0)
}

fn log_gone(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db.query_row(
        "SELECT gone FROM logs WHERE id = ?1",
        params![log],
        |r| r.get::<_, i64>(0),
    )? != 0)
}

/// Quita un mensaje y lo que cuelga de él.
fn drop_message(tx: &Transaction, id: &Id32) -> Result<()> {
    // Con el mensaje se va la conversación que colgaba de él.
    let inside: Vec<Id32> = {
        let mut q = tx.prepare_cached("SELECT id FROM messages WHERE thread = ?1")?;
        q.query_map(params![id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for message in &inside {
        drop_message(tx, message)?;
    }
    tx.execute("DELETE FROM thread_reads WHERE root = ?1", params![id])?;
    for (table, column) in [
        ("messages", "id"),
        ("reactions", "message"),
        ("links", "message"),
        ("poll_votes", "message"),
        ("mentions", "message"),
        ("drafts", "thread"),
        // Borrado de verdad: su adjunto ya puede irse del disco.
        ("kept_files", "message"),
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE {column} = ?1"),
            params![id],
        )?;
    }
    Ok(())
}

/// Lo más que podía ocupar un archivo enviado a `log` en el instante `ts`.
fn file_limit_at(db: &Connection, log: &Id32, is_server: bool, ts: u64) -> Result<u64> {
    if !is_server {
        return Ok(DEFAULT_FILE_LIMIT);
    }
    let bytes: Option<i64> = db
        .query_row(
            "SELECT bytes FROM file_limits WHERE log = ?1 AND at <= ?2
             ORDER BY at DESC LIMIT 1",
            params![log, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bytes.map_or(DEFAULT_FILE_LIMIT, |b| b as u64))
}

/// Si cualquier miembro podía enviar archivos a `log` en el instante `ts`.
fn files_open_at(db: &Connection, log: &Id32, ts: u64) -> Result<bool> {
    let open: Option<bool> = db
        .query_row(
            "SELECT open FROM file_policies WHERE log = ?1 AND at <= ?2
             ORDER BY at DESC LIMIT 1",
            params![log, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(open.unwrap_or(true))
}

/// Si `author` podía enviar un archivo a ese servidor en el instante `ts`:
/// cualquiera mientras esté abierto; si no, el dueño y los administradores.
fn may_send_files(db: &Connection, log: &Id32, author: &Id32, ts: u64) -> Result<bool> {
    may_send_files_at(db, log, author, ts, None)
}

/// Lo mismo para un evento suyo ya firmado: con el cargo que tenía en él.
fn may_send_files_at(
    db: &Connection,
    log: &Id32,
    author: &Id32,
    ts: u64,
    at: Option<(&AuthorId, u64)>,
) -> Result<bool> {
    if files_open_at(db, log, ts)? {
        return Ok(true);
    }
    let owner = match at {
        Some((device, seq)) => owner_at(db, log, author, device, seq)?,
        None => log_info(db, log)?.and_then(|i| i.owner).as_ref() == Some(author),
    };
    Ok(owner
        || match at {
            Some((device, seq)) => admin_at(db, log, author, device, seq)?,
            None => is_admin(db, log, author)?,
        })
}

/// Si `member` está silenciado en el instante `ts`, hasta cuándo.
fn silenced_until(db: &Connection, log: &Id32, member: &Id32, ts: u64) -> Result<Option<u64>> {
    let until: Option<i64> = db
        .query_row(
            "SELECT until FROM mutes WHERE log = ?1 AND member = ?2 AND at <= ?3
             ORDER BY at DESC LIMIT 1",
            params![log, member, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(until.filter(|u| *u > ts as i64).map(|u| u as u64))
}

/// Elimina un servidor de este equipo: lo esconde y borra su contenido y
/// las claves con que se leía. Los eventos firmados se conservan, ya
/// ilegibles, para poder contárselo a los miembros que aún no lo saben.
fn delete_server(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute(
        "UPDATE logs SET gone = 1, deleted = 1 WHERE id = ?1 AND kind = ?2",
        params![log, KIND_SERVER],
    )?;
    for table in [
        "reactions",
        "poll_votes",
        "links",
        "messages",
        "artifacts",
        "board",
        "epochs",
        "invites",
        "hosted",
        "reads",
        "thread_reads",
        "pending",
        "pending_channels",
        "late",
        "pending_joins",
        "join_via",
        "role_sets",
        "removed",
        "mentions",
        "handles",
        "handle_fixes",
        "file_limits",
        "file_policies",
        "calendar",
        "secrets",
        "secret_members",
        "private_waiting",
        "tasks",
        "task_marks",
        "wiki",
        "wiki_votes",
        "drafts",
        "kept_files",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE log = ?1"), params![log])?;
    }
    Ok(())
}

fn has_pending_join(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM pending_joins WHERE log = ?1",
            params![log],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn epoch_key(db: &Connection, log: &Id32, epoch: &EpochId) -> Result<Option<Key>> {
    Ok(db
        .query_row(
            "SELECT key FROM epochs WHERE log = ?1 AND id = ?2",
            params![log, epoch],
            |r| r.get(0),
        )
        .optional()?)
}


/// Ya no espera.
fn unpend(tx: &Transaction, n: i64) -> Result<()> {
    tx.execute("DELETE FROM pending WHERE n = ?1", params![n])?;
    tx.execute("DELETE FROM pending_channels WHERE n = ?1", params![n])?;
    Ok(())
}

/// Si ya esperan, sin que les falte una clave, tantos eventos de ese
/// servidor, o de ese autor en él, que no cabe ninguno más: ver `MAX_WAITING`.
fn waiting_full(db: &Connection, log: &Id32, author: &AuthorId) -> Result<bool> {
    // Solo cuenta lo que espera a un canal, que es lo que puede no llegar
    // nunca. Lo demás espera como antes de que hubiera tope: si contara, una
    // sola fila que espera un canal inexistente haría esperar cualquier
    // borrado o edición sin destino, y al llenarse frenaría a su autor.
    let (all, mine): (i64, i64) = db.query_row(
        "SELECT COUNT(*), COALESCE(SUM(e.author = ?2), 0)
         FROM pending_channels w JOIN events e ON e.n = w.n WHERE w.log = ?1",
        params![log, author.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(all >= MAX_WAITING || mine >= MAX_WAITING_AUTHOR)
}

/// Si de ese autor ya esperan a su hora tantos eventos en ese servidor o
/// conversación que no cabe ninguno más: ver `MAX_EARLY_AUTHOR`. Solo cuenta
/// lo suyo: lo de los demás no le quita sitio.
fn early_full(db: &Connection, log: &Id32, author: &AuthorId) -> Result<bool> {
    let mine: i64 = db.query_row(
        "SELECT COUNT(*) FROM pending p JOIN events e ON e.n = p.n
         WHERE p.log = ?1 AND p.due IS NOT NULL AND e.author = ?2",
        params![log, author.0],
        |r| r.get(0),
    )?;
    Ok(mine >= MAX_EARLY_AUTHOR)
}

/// Una hora en milisegundos tal como se guarda en la base.
fn sql_time(ms: u64) -> i64 {
    ms.min(i64::MAX as u64) as i64
}

/// Apunta que el evento `n` espera a ese canal. Ya cuenta en la espera.
fn wait_for_channel(tx: &Transaction, n: i64, log: &Id32, channel: &ChannelId) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO pending_channels(n, log, channel) VALUES(?1, ?2, ?3)",
        params![n, log, channel],
    )?;
    Ok(())
}

/// Al expulsar o vetar a alguien, lo suyo que esperaba deja de esperar y
/// se queda sin efecto: si no, ocuparía la espera para siempre. Lo que espera
/// a una clave sigue esperando: puede ser de antes de la expulsión.
///
/// Lo que espera a su hora también sigue esperando: esa espera se acaba sola
/// y tiene su propio tope por autor. Si se quitara, este equipo lo enseñaría
/// antes de su hora y otro al que la expulsión le llegue después no: el
/// resultado dependería del orden de llegada. A su hora se mira como todo:
/// si de quien salió ya no cuenta, se descarta.
fn drop_waiting(tx: &Transaction, log: &Id32, member: &Id32) -> Result<()> {
    let gone = "SELECT p.n FROM pending p JOIN events e ON e.n = p.n
         WHERE p.log = ?1 AND p.due IS NULL
         AND (p.epoch IS NULL OR p.epoch IN (SELECT id FROM epochs WHERE log = ?1))
         AND COALESCE((SELECT a.person FROM authors a WHERE a.author = e.author), e.author) = ?2";
    tx.execute(
        &format!("DELETE FROM pending_channels WHERE n IN ({gone})"),
        params![log, member],
    )?;
    tx.execute(&format!("DELETE FROM pending WHERE n IN ({gone})"), params![log, member])?;
    Ok(())
}

/// A qué canal tiene que esperar un contenido, si lo dice.
fn waits_for(payload: &Payload) -> Option<ChannelId> {
    match payload {
        Payload::Message { channel, .. }
        | Payload::Reply { channel, .. }
        | Payload::File { channel, .. }
        | Payload::ArtifactAdd { channel, .. }
        | Payload::BoardPut { channel, .. }
        | Payload::BoardDel { channel, .. }
        | Payload::Sticker { channel, .. }
        | Payload::Poll { channel, .. }
        | Payload::TaskAdd { channel, .. }
        | Payload::CalendarPut { channel, .. }
        | Payload::WikiAdd { channel, .. } => Some(*channel),
        _ => None,
    }
}


/// Descifra (si hace falta) y aplica el contenido de un evento.
fn content_step(tx: &Transaction, ev: &Event, n: i64, is_server: bool, now: u64) -> Result<Step> {
    let b = &ev.body;
    let author = ev.person();
    let ignored = Step::Done {
        effective: false,
        content: None,
    };
    let (payload, sealed) = match &b.payload {
        Payload::Sealed { epoch, data } => match epoch_key(tx, &b.log, epoch)? {
            None => return Ok(Step::Pending(Some(*epoch))),
            Some(key) => match open_payload(&key, &b.log, &b.author, b.seq, data) {
                Some(Payload::Unknown) => return Ok(Step::Unknown),
                Some(payload) => (payload, true),
                None => return Ok(ignored),
            },
        },
        Payload::Unknown => return Ok(Step::Unknown),
        p if p.is_content() => (p.clone(), false),
        _ => return Ok(ignored),
    };
    let stored = content::Stored {
        n,
        id: &ev.id,
        log: &b.log,
        author: &b.author,
        person: &author,
        seq: b.seq,
        ts: b.ts,
        shown: b.ts.min(now),
        now,
    };
    Ok(
        match content::touch(tx, &stored, &payload, is_server)? {
            Outcome::Applied => Step::Done {
                effective: true,
                content: sealed.then_some(payload),
            },
            Outcome::Ignored => ignored,
            Outcome::NotReady if is_server && waiting_full(tx, &b.log, &b.author)? => {
                Step::Full(waits_for(&payload))
            }
            Outcome::NotReady => Step::NotReady(waits_for(&payload)),
            // Por la hora, se sabe cuándo deja de esperar. Si no, es un
            // archivo que aún no cabe: espera a que cambie lo que lo permite.
            Outcome::TooBig => match content::due_at(b.ts, now) {
                Some(due) => Step::Early(due),
                None => Step::Pending(None),
            },
            // Queda apuntado a qué se refiere: se aplica cuando llegue.
            Outcome::NoTarget => ignored,
        },
    )
}

/// Si un canal no admite artefactos, qué hacer con el evento: esperar a que
/// llegue el canal o ignorarlo. Solo los canales de texto y las
/// conversaciones directas los admiten.
fn board_channel(
    tx: &Transaction,
    log: &Id32,
    channel: &ChannelId,
    is_server: bool,
) -> Result<Option<Outcome>> {
    if !is_server {
        return Ok((*channel != DM_CHANNEL).then_some(Outcome::Ignored));
    }
    let kind = tx
        .query_row(
            "SELECT CASE WHEN deleted THEN -1 ELSE kind END FROM channels
             WHERE log = ?1 AND id = ?2",
            params![log, channel],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    Ok(match kind {
        None => Some(Outcome::NotReady),
        Some(kind) if kind != CHANNEL_TEXT => Some(Outcome::Ignored),
        Some(_) => None,
    })
}

/// Pone (`data`) o quita un elemento del tablero, salvo que ya tenga un
/// cambio más reciente. A igual hora decide el autor, para que todos
/// lleguen a lo mismo sea cual sea el orden en que reciban los eventos.
fn board_set(
    tx: &Transaction,
    log: &Id32,
    channel: &ChannelId,
    id: &BoardItemId,
    data: Option<&String>,
    ts: u64,
    author: &Id32,
) -> Result<usize> {
    Ok(tx.execute(
        "INSERT INTO board(log, channel, id, data, ts, author, deleted)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(log, channel, id) DO UPDATE SET
             data = excluded.data, ts = excluded.ts,
             author = excluded.author, deleted = excluded.deleted
         WHERE excluded.ts >= board.ts",
        params![
            log,
            channel,
            id,
            data.map(String::as_str).unwrap_or(""),
            ts as i64,
            author,
            data.is_none()
        ],
    )?)
}

/// Aplica un contenido reservado a unas personas. Sin su clave se apunta
/// para cuando llegue, si es que es para mí.
#[allow(clippy::too_many_arguments)]
fn apply_private(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    event: &Id32,
    secret: &EpochId,
    data: &[u8],
    is_server: bool,
    ts: u64,
) -> Result<Outcome> {
    let key: Option<Key> = tx
        .query_row(
            "SELECT key FROM secrets WHERE log = ?1 AND id = ?2",
            params![log, secret],
            |r| r.get(0),
        )
        .optional()?;
    let Some(key) = key else {
        tx.execute(
            "INSERT OR IGNORE INTO private_waiting(log, event, secret) VALUES(?1, ?2, ?3)",
            params![log, event, secret],
        )?;
        return Ok(Outcome::Ignored);
    };
    match open_private(&key, log, author, data) {
        // Lo reservado lleva siempre a quién va.
        Some(put @ Payload::CalendarPut { .. }) => {
            let Payload::CalendarPut { audience, .. } = &put else {
                unreachable!()
            };
            if audience.is_empty() {
                return Ok(Outcome::Ignored);
            }
            calendar_put(tx, log, author, event, &put, Some(secret), is_server, ts)
        }
        _ => Ok(Outcome::Ignored),
    }
}

/// Pone o cambia un evento del calendario, salvo que ya tenga un cambio más
/// reciente. Solo el dueño del servidor. Con `secret`, es la clave con la
/// que llegó y se apunta a quién va dirigido.
#[allow(clippy::too_many_arguments)]
fn calendar_put(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    event: &Id32,
    put: &Payload,
    secret: Option<&EpochId>,
    is_server: bool,
    ts: u64,
) -> Result<Outcome> {
    let Payload::CalendarPut {
        channel,
        id,
        title,
        note,
        start,
        end,
        all_day,
        color,
        audience,
    } = put
    else {
        return Ok(Outcome::Ignored);
    };
    if !is_server || !valid_calendar(title, note, *start, *end, *color, audience) {
        return Ok(Outcome::Ignored);
    }
    if let Some(early) = board_channel(tx, log, channel, is_server)? {
        return Ok(early);
    }
    let owner = log_info(tx, log)?.and_then(|i| i.owner);
    if owner.as_ref() != Some(author) {
        return Ok(Outcome::Ignored);
    }
    let n = tx.execute(
        "INSERT INTO calendar(id, log, channel, author, title, note, starts, ends, all_day, color, ts, secret, first)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
             title = excluded.title, note = excluded.note, starts = excluded.starts,
             ends = excluded.ends, all_day = excluded.all_day, color = excluded.color,
             ts = excluded.ts, secret = excluded.secret
         WHERE calendar.log = excluded.log AND calendar.author = excluded.author
           AND excluded.ts >= calendar.ts",
        params![
            id,
            log,
            channel,
            author,
            title,
            note,
            *start as i64,
            *end as i64,
            all_day,
            color,
            ts as i64,
            secret,
            event
        ],
    )?;
    if n == 0 {
        return Ok(Outcome::Ignored);
    }
    if let Some(secret) = secret {
        for member in audience.iter().chain([author]) {
            tx.execute(
                "INSERT OR IGNORE INTO secret_members(log, secret, member) VALUES(?1, ?2, ?3)",
                params![log, secret, member],
            )?;
        }
    }
    Ok(Outcome::Applied)
}

/// Aplica un evento de mensajería (mensaje, respuesta, edición, borrado o
/// reacción) ya en claro.
fn apply_content(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    id: &Id32,
    payload: &Payload,
    is_server: bool,
    ts: u64,
    shown: u64,
    at: (&AuthorId, u64),
) -> Result<Outcome> {
    let done = |n: usize| {
        if n > 0 {
            Outcome::Applied
        } else {
            Outcome::Ignored
        }
    };
    if let Payload::Private { secret, data } = payload {
        return apply_private(tx, log, author, id, secret, data, is_server, ts);
    }
    static NO_TEXT: String = String::new();
    let mut sticker = None;
    let mut poll = None;
    // Dentro de una conversación solo van mensajes, y ninguno abre otra.
    let (payload, thread) = match payload {
        Payload::Thread { root, inner } => {
            let plain = matches!(
                **inner,
                Payload::Message { .. }
                    | Payload::Reply { .. }
                    | Payload::File { .. }
                    | Payload::Sticker { .. }
            );
            let nested: Option<bool> = tx
                .query_row(
                    "SELECT thread IS NOT NULL FROM messages WHERE id = ?1 AND log = ?2",
                    params![root, log],
                    |r| r.get(0),
                )
                .optional()?;
            if !plain || root == id || nested == Some(true) {
                return Ok(Outcome::Ignored);
            }
            (&**inner, Some(root))
        }
        other => (other, None),
    };
    let (channel, text, reply_to, file) = match payload {
        Payload::Message { channel, text } => (channel, text, None, None),
        Payload::Poll {
            channel,
            question,
            options,
            multiple,
        } => {
            if !valid_poll(question, options) {
                return Ok(Outcome::Ignored);
            }
            let def = PollDef {
                options: options.clone(),
                multiple: *multiple,
            };
            poll = Some(postcard::to_stdvec(&def).expect("serializar encuesta"));
            (channel, question, None, None)
        }
        Payload::PollVote { target, options } => {
            if !valid_poll_vote(options) {
                return Ok(Outcome::Ignored);
            }
            // Después del cierre no cuenta.
            let closed: Option<i64> = tx
                .query_row(
                    "SELECT poll_closed FROM messages WHERE id = ?1 AND log = ?2",
                    params![target, log],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            if closed.is_some_and(|c| c <= ts as i64) {
                return Ok(Outcome::Ignored);
            }
            // Como las reacciones: sin su encuesta no se guarda.
            if !message_exists(tx, log, target)? {
                return Ok(Outcome::NoTarget);
            }
            tx.execute(
                "INSERT INTO poll_votes(log, message, author, options, ts)
                 VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(message, author) DO UPDATE
                 SET options = excluded.options, ts = excluded.ts",
                params![log, target, author, options, ts as i64],
            )?;
            return Ok(Outcome::Applied);
        }
        Payload::PollClose { target } => {
            let n = tx.execute(
                "UPDATE messages SET poll_closed = ?1
                 WHERE id = ?2 AND log = ?3 AND author = ?4
                   AND poll IS NOT NULL AND poll_closed IS NULL",
                params![ts as i64, target, log, author],
            )?;
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        Payload::Sticker {
            channel,
            reply_to,
            file,
            pack,
        } => {
            if !valid_sticker(file) || !pack.is_valid() {
                return Ok(Outcome::Ignored);
            }
            sticker = Some(pack);
            (channel, &NO_TEXT, reply_to.as_ref(), Some(file))
        }
        Payload::Reply {
            channel,
            text,
            reply_to,
        } => (channel, text, Some(reply_to), None),
        Payload::File {
            channel,
            text,
            reply_to,
            file,
        } => (channel, text, reply_to.as_ref(), Some(file)),
        Payload::Edit { target, text } => {
            if !valid_text(text) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "UPDATE messages SET text = ?1, edited = 1
                 WHERE id = ?2 AND log = ?3 AND author = ?4 AND poll IS NULL",
                params![text, target, log, author],
            )?;
            if n > 0 {
                // Las menciones eran del texto anterior; las del nuevo
                // llegan después, si las tiene.
                tx.execute("DELETE FROM mentions WHERE message = ?1", params![target])?;
                let (channel, at): (ChannelId, i64) = tx.query_row(
                    "SELECT channel, ts FROM messages WHERE id = ?1",
                    params![target],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                set_links(tx, target, log, &channel, at, text)?;
            }
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        Payload::Delete { target } => {
            let n = tx.execute(
                "DELETE FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                params![target, log, author],
            )?;
            if n > 0 {
                drop_message(tx, target)?;
            }
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        // Las reacciones se guardan aunque el mensaje aún no haya llegado;
        // solo se muestran si el mensaje existe en el mismo registro.
        Payload::React { target, emoji, on } => {
            if !valid_emoji(emoji) {
                return Ok(Outcome::Ignored);
            }
            // Sin su mensaje no se guarda: al llegar, o al volver a valer, se
            // rehace con él.
            if !message_exists(tx, log, target)? {
                return Ok(Outcome::NoTarget);
            }
            let n = if *on {
                tx.execute(
                    "INSERT OR IGNORE INTO reactions(log, message, author, emoji)
                     VALUES(?1, ?2, ?3, ?4)",
                    params![log, target, author, emoji],
                )?
            } else {
                tx.execute(
                    "DELETE FROM reactions
                     WHERE log = ?1 AND message = ?2 AND author = ?3 AND emoji = ?4",
                    params![log, target, author, emoji],
                )?
            };
            return Ok(done(n));
        }
        Payload::ArtifactAdd { channel, kind } => {
            if !valid_artifact(kind) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            // En un servidor decide su dueño qué hay en cada canal.
            if is_server {
                let owner = owner_at(tx, log, author, at.0, at.1)?;
                if !owner {
                    return Ok(Outcome::Ignored);
                }
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO artifacts(log, channel, kind) VALUES(?1, ?2, ?3)",
                params![log, channel, kind],
            )?;
            return Ok(done(n));
        }
        Payload::BoardPut { channel, items } => {
            if !valid_board_put(items) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let mut n = 0;
            for (id, data) in items {
                n += board_set(tx, log, channel, id, Some(data), ts, author)?;
            }
            return Ok(done(n));
        }
        Payload::BoardDel { channel, ids } => {
            if ids.is_empty() || ids.len() > MAX_BOARD_ITEMS {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let mut n = 0;
            for id in ids {
                n += board_set(tx, log, channel, id, None, ts, author)?;
            }
            return Ok(done(n));
        }
        put @ Payload::CalendarPut { audience, .. } => {
            // Con público elegido solo vale dentro de un `Private`.
            if !audience.is_empty() {
                return Ok(Outcome::Ignored);
            }
            return calendar_put(tx, log, author, id, put, None, is_server, ts);
        }
        Payload::CalendarDelete { id: target } => {
            let boss = is_server && owner_at(tx, log, author, at.0, at.1)?;
            let n = tx.execute(
                "DELETE FROM calendar WHERE id = ?1 AND log = ?2 AND (author = ?3 OR ?4)",
                params![target, log, author, boss],
            )?;
            return Ok(done(n));
        }
        Payload::WikiAdd {
            channel,
            title,
            body,
        } => {
            // Las wikis son de los servidores; escribe cualquier miembro.
            if !is_server || !valid_wiki(title, body) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO wiki(id, log, channel, author, title, body, ts, edited)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![id, log, channel, author, title, body, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::WikiEdit {
            target,
            title,
            body,
        } => {
            if !valid_wiki(title, body) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "UPDATE wiki SET title = ?1, body = ?2, edited = ?3
                 WHERE id = ?4 AND log = ?5 AND author = ?6 AND edited <= ?3",
                params![title, body, ts as i64, target, log, author],
            )?;
            return Ok(done(n));
        }
        Payload::WikiVote { target, rev, vote } => {
            if !is_server || !(-1..=1).contains(vote) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT INTO wiki_votes(log, article, author, rev, vote, ts)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(article, author) DO UPDATE
                 SET rev = excluded.rev, vote = excluded.vote, ts = excluded.ts
                 WHERE excluded.ts >= wiki_votes.ts AND wiki_votes.log = excluded.log",
                params![log, target, author, *rev as i64, vote, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::WikiSkill {
            target,
            lead,
            trail,
        } => {
            if !valid_skill_edges(lead, trail) {
                return Ok(Outcome::Ignored);
            }
            let writer: Option<Id32> = tx
                .query_row(
                    "SELECT author FROM wiki WHERE id = ?1 AND log = ?2",
                    params![target, log],
                    |r| r.get(0),
                )
                .optional()?;
            return match writer {
                None => Ok(Outcome::NoTarget),
                Some(writer) if &writer != author => Ok(Outcome::Ignored),
                Some(_) => Ok(done(tx.execute(
                    "UPDATE wiki SET skill = 1, lead = ?1, trail = ?2 WHERE id = ?3",
                    params![lead, trail, target],
                )?)),
            };
        }
        Payload::WikiDelete { target } => {
            let writer: Option<Id32> = tx
                .query_row(
                    "SELECT author FROM wiki WHERE id = ?1 AND log = ?2",
                    params![target, log],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(writer) = writer else {
                return Ok(Outcome::NoTarget);
            };
            let owner = owner_at(tx, log, author, at.0, at.1)?;
            if &writer != author && !owner && !admin_at(tx, log, author, at.0, at.1)? {
                return Ok(Outcome::Ignored);
            }
            tx.execute("DELETE FROM wiki WHERE id = ?1", params![target])?;
            tx.execute("DELETE FROM wiki_votes WHERE article = ?1", params![target])?;
            // Con el artículo se va su conversación.
            drop_message(tx, target)?;
            return Ok(Outcome::Applied);
        }
        Payload::TaskAdd {
            channel,
            title,
            note,
            assignee,
        } => {
            // Las listas de tareas son de los servidores, y las lleva su dueño.
            if !is_server || !valid_task(title, note) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let owner = owner_at(tx, log, author, at.0, at.1)?;
            if !owner {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO tasks(id, log, channel, author, assignee, title, note, ts, edited, assigned)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?8)",
                params![id, log, channel, author, assignee, title, note, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::TaskEdit {
            target,
            title,
            note,
        } => {
            if !valid_task(title, note) {
                return Ok(Outcome::Ignored);
            }
            // Las cambia quien las creó o quien sea dueño en ese evento.
            let boss = is_server && owner_at(tx, log, author, at.0, at.1)?;
            let n = tx.execute(
                "UPDATE tasks SET title = ?1, note = ?2, edited = ?3
                 WHERE id = ?4 AND log = ?5 AND (author = ?6 OR ?7) AND edited <= ?3",
                params![title, note, ts as i64, target, log, author, boss],
            )?;
            return Ok(done(n));
        }
        Payload::TaskAssign { target, assignee } => {
            let boss = is_server && owner_at(tx, log, author, at.0, at.1)?;
            let n = tx.execute(
                "UPDATE tasks SET assignee = ?1, assigned = ?2
                 WHERE id = ?3 AND log = ?4 AND (author = ?5 OR ?6) AND assigned <= ?2",
                params![assignee, ts as i64, target, log, author, boss],
            )?;
            return Ok(done(n));
        }
        Payload::TaskDone { target, done: on } => {
            if !is_server {
                return Ok(Outcome::Ignored);
            }
            let exists = tx
                .prepare_cached("SELECT 1 FROM tasks WHERE id = ?1 AND log = ?2")?
                .exists(params![target, log])?;
            if !exists {
                return Ok(Outcome::NoTarget);
            }
            let n = tx.execute(
                "INSERT INTO task_marks(log, task, author, done, ts) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(task, author) DO UPDATE SET done = excluded.done, ts = excluded.ts
                 WHERE excluded.ts >= task_marks.ts",
                params![log, target, author, on, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::TaskDelete { target } => {
            let boss = is_server && owner_at(tx, log, author, at.0, at.1)?;
            let n = tx.execute(
                "DELETE FROM tasks WHERE id = ?1 AND log = ?2 AND (author = ?3 OR ?4)",
                params![target, log, author, boss],
            )?;
            if n > 0 {
                // Con la tarea se va su conversación.
                drop_message(tx, target)?;
                tx.execute("DELETE FROM task_marks WHERE task = ?1", params![target])?;
            }
            return Ok(done(n));
        }
        Payload::Handle { handle } => {
            if !valid_handle(handle) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT INTO handles(log, member, handle, ts) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(log, member) DO UPDATE
                 SET handle = excluded.handle, ts = excluded.ts
                 WHERE excluded.ts >= ts",
                params![log, author, handle, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::Mentions { target, items } => {
            if !valid_mentions(items) {
                return Ok(Outcome::Ignored);
            }
            // Solo quien escribió el mensaje dice a quién menciona.
            let own = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                    params![target, log, author],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !own {
                return Ok(Outcome::NoTarget);
            }
            // Mencionar a todos es cosa del dueño y los administradores.
            let everyone = is_server && {
                let owner = owner_at(tx, log, author, at.0, at.1)?;
                owner || admin_at(tx, log, author, at.0, at.1)?
            };
            tx.execute("DELETE FROM mentions WHERE message = ?1", params![target])?;
            let mut n = 0;
            for m in items {
                let who: &[u8] = match &m.who {
                    Some(id) => id,
                    None if everyone => &[],
                    None => continue,
                };
                n += tx.execute(
                    "INSERT OR IGNORE INTO mentions(message, start, len, who, log)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![target, m.start, m.len, who, log],
                )?;
            }
            return Ok(done(n));
        }
        Payload::Links { target, previews } => {
            if previews.is_empty()
                || previews.len() > links::MAX_PREVIEWS
                || !previews.iter().all(LinkPreview::is_valid)
            {
                return Ok(Outcome::Ignored);
            }
            // Solo quien escribió el mensaje dice cómo se ven sus enlaces.
            let own = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                    params![target, log, author],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !own {
                return Ok(Outcome::NoTarget);
            }
            let mut n = 0;
            for p in previews {
                n += tx.execute(
                    "UPDATE links SET title = ?3, description = ?4, site = ?5, image = ?6
                     WHERE message = ?1 AND url = ?2",
                    params![
                        target,
                        p.url,
                        p.title,
                        p.description,
                        p.site,
                        (!p.image.is_empty()).then_some(&p.image)
                    ],
                )?;
            }
            return Ok(done(n));
        }
        _ => return Ok(Outcome::Ignored),
    };

    if is_server {
        let known = tx
            .query_row(
                "SELECT CASE WHEN deleted THEN -1 ELSE kind END FROM channels
                 WHERE log = ?1 AND id = ?2",
                params![log, channel],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        match known {
            None => return Ok(Outcome::NotReady),
            // En un canal de voz no se escribe.
            Some(kind) if kind != CHANNEL_TEXT => return Ok(Outcome::Ignored),
            Some(_) => {}
        }
    } else if *channel != DM_CHANNEL {
        return Ok(Outcome::Ignored);
    }
    // Un moderador ya lo había quitado antes de que llegara.
    if is_server {
        let removed: Option<bool> = tx
            .query_row(
                "SELECT by_owner OR NOT EXISTS(SELECT 1 FROM logs WHERE id = ?1 AND owner = ?3)
                 FROM removed WHERE log = ?1 AND message = ?2",
                params![log, id, author],
                |r| r.get(0),
            )
            .optional()?;
        if removed == Some(true) {
            return Ok(Outcome::Ignored);
        }
    }
    // Con un adjunto, el texto puede faltar.
    let text_ok = match file {
        Some(file) => file.is_valid() && (text.is_empty() || valid_text(text)),
        None => valid_text(text),
    };
    if !text_ok {
        return Ok(Outcome::Ignored);
    }
    // Un archivo que hoy no cabe o que su autor no podía enviar se queda
    // esperando: puede valer cuando llegue lo que el dueño decidió.
    if let Some(file) = file
        && sticker.is_none()
        && (file.size > file_limit_at(tx, log, is_server, ts)?
            || (is_server && !may_send_files_at(tx, log, author, ts, Some(at))?))
    {
        return Ok(Outcome::TooBig);
    }
    let raw = file.map(|f| postcard::to_stdvec(f).expect("serializar adjunto"));
    tx.execute(
        "INSERT OR IGNORE INTO messages(id, log, channel, author, ts, text, reply_to, file, file_id, file_kind, pack, pack_id, gif, poll, thread)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            log,
            channel,
            author,
            shown as i64,
            text,
            reply_to,
            raw,
            file.map(|f| f.id),
            file.map(|f| if sticker.is_some() {
                FILE_STICKER
            } else {
                file_kind(f)
            }),
            sticker.map(|p| postcard::to_stdvec(p).expect("serializar pack")),
            sticker.map(|p| p.id),
            file.and_then(|f| (sticker.is_none() && f.is_gif()).then_some(1)),
            poll,
            thread
        ],
    )?;
    if tx.changes() > 0 {
        set_links(tx, id, log, channel, shown as i64, text)?;
    }
    // Su adjunto se queda en el disco aunque el mensaje deje de verse.
    for kept in [file.map(|f| f.id), sticker.map(|p| p.id)].into_iter().flatten() {
        tx.execute(
            "INSERT OR IGNORE INTO kept_files(file_id, log, message) VALUES(?1, ?2, ?3)",
            params![kept, log, id],
        )?;
    }
    Ok(Outcome::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::{Root, Signer};
    use crate::event::ProfileBody;

    mod a_medias;
    mod cinco_equipos;
    mod dos_equipos;
    mod varias_salidas;
    mod listas;
    mod ordenes;
    mod contenido;
    mod revision;
    mod ceder;
    mod banco;
    mod arreglo_a;
    mod arreglo_b;
    mod arreglo_c;
    mod arreglo_d;
    mod arreglo_e;
    mod arreglo_f;
    mod arreglo_g;
    mod arreglo_h;
    mod arreglo_i;
    mod arreglo_j;
    mod arreglo_k;
    mod exhaustiva;

    struct Peer {
        dir: tempfile::TempDir,
        store: Store,
        sk: SecretKey,
        pq: PqSigner,
        id: Id32,
    }

    #[test]
    fn la_base_se_cifra_y_migra() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("friendzz.db");
        let key = [9u8; 32];
        // Base antigua, sin cifrar.
        let seed = Store::open(&path, None).unwrap().pq_seed().unwrap();
        assert!(is_plain_db(&path).unwrap());
        // Al abrirla con clave se convierte y conserva los datos.
        let mut store = Store::open(&path, Some(&key)).unwrap();
        assert_eq!(store.pq_seed().unwrap(), seed);
        store.set_flag("x", true).unwrap();
        drop(store);
        assert!(!is_plain_db(&path).unwrap());
        assert!(has_encrypted_db(dir.path()).unwrap());
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"pq_seed"));
        // Sin la clave, o con otra, no se abre.
        assert!(Store::open(&path, None).is_err());
        assert!(Store::open(&path, Some(&[1u8; 32])).is_err());
        assert!(Store::open(&path, Some(&key)).unwrap().flag("x").unwrap());
    }

    fn peer() -> Peer {
        let dir = tempfile::TempDir::new().unwrap();
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        let sk = store.secret_key().unwrap();
        let pq = PqSigner::from_seed(&store.pq_seed().unwrap());
        let id = *sk.public().as_bytes();
        Peer {
            dir,
            store,
            sk,
            pq,
            id,
        }
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn message(text: &str) -> Payload {
        Payload::Message {
            channel: DM_CHANNEL,
            text: text.into(),
        }
    }

    #[test]
    fn el_contenido_va_cifrado_y_espera_a_su_clave() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();

        let (first, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("texto secreto"), 10)
            .unwrap();
        let key = applied.new_epoch.expect("la primera vez se crea una época");
        assert!(applied.effective);
        assert!(matches!(first.body.payload, Payload::Sealed { .. }));
        assert!(!contains(&first.raw.body, b"texto secreto"));

        // La edición usa la misma época, sin clave nueva.
        let edit = Payload::Edit {
            target: first.id,
            text: "texto corregido".into(),
        };
        let (second, applied) = a.store.append(&a.sk, &a.pq, log, edit, 11).unwrap();
        assert!(applied.new_epoch.is_none());

        // Beto recibe los dos eventos antes que la clave: se guardan, pero
        // no se ven.
        for ev in [&first, &second] {
            let event = Event::verify(ev.raw.clone()).unwrap();
            assert!(event.pq_ok(a.pq.public()));
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 20).unwrap() else {
                panic!("debía guardarse");
            };
            assert!(!applied.effective);
        }
        assert_eq!(b.store.pending_epochs(&log).unwrap(), [epoch_id(&key)]);
        assert!(
            b.store
                .messages(&log, &DM_CHANNEL, &b.id, None, 10)
                .unwrap()
                .is_empty()
        );

        // Una clave que no es no sirve de nada.
        let other: Key = crypto::random();
        assert!(b.store.add_epoch(&log, &other, 20).unwrap());
        assert!(b.store.apply_pending(&log, 20).unwrap().is_empty());

        // Con la buena se aplican los dos, en orden.
        assert!(b.store.add_epoch(&log, &key, 20).unwrap());
        assert!(!b.store.add_epoch(&log, &key, 20).unwrap());
        assert_eq!(b.store.apply_pending(&log, 20).unwrap().len(), 2);
        let seen = b
            .store
            .messages(&log, &DM_CHANNEL, &b.id, None, 10)
            .unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].text, "texto corregido");
        assert!(seen[0].edited);
        assert!(b.store.pending_epochs(&log).unwrap().is_empty());
        drop((a.dir, b.dir));
    }

    #[test]
    fn en_el_tablero_queda_el_cambio_mas_reciente() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();
        let give = |to: &mut Peer, ev: &Event| {
            let event = Event::verify(ev.raw.clone()).expect("debe aceptarse");
            match to.store.ingest(&event, &to.id, 1000).unwrap() {
                Ingest::Applied(applied) => applied,
                _ => panic!("debía guardarse"),
            }
        };
        let put = |id: u8, data: &str| Payload::BoardPut {
            channel: DM_CHANNEL,
            items: vec![([id; 16], data.to_string())],
        };
        let board = |p: &Peer| -> Vec<(String, String)> {
            p.store
                .board(&log, &DM_CHANNEL, None)
                .unwrap()
                .into_iter()
                .map(|i| (i.id, i.data))
                .collect()
        };

        // Ana activa el tablero y pone dos elementos.
        let (on, applied) = a
            .store
            .append(
                &a.sk,
                &a.pq,
                log,
                Payload::ArtifactAdd {
                    channel: DM_CHANNEL,
                    kind: "board".into(),
                },
                10,
            )
            .unwrap();
        let key_a = applied.new_epoch.unwrap();
        b.store.add_epoch(&log, &key_a, 10).unwrap();
        assert!(give(&mut b, &on).effective);
        assert_eq!(b.store.artifacts(&log, &DM_CHANNEL).unwrap(), ["board"]);
        let (first, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(1, "uno"), 20)
            .unwrap();
        let (second, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(2, "dos"), 21)
            .unwrap();
        give(&mut b, &first);
        give(&mut b, &second);

        // Beto cambia el primero más tarde y quita el segundo.
        let (edit, applied) = b
            .store
            .append(&b.sk, &b.pq, log, put(1, "uno bis"), 30)
            .unwrap();
        a.store
            .add_epoch(&log, &applied.new_epoch.unwrap(), 30)
            .unwrap();
        let (gone, _) = b
            .store
            .append(
                &b.sk,
                &b.pq,
                log,
                Payload::BoardDel {
                    channel: DM_CHANNEL,
                    ids: vec![[2; 16]],
                },
                31,
            )
            .unwrap();
        // Y Ana, sin saberlo aún, había tocado el primero antes que Beto.
        let (stale, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(1, "viejo"), 25)
            .unwrap();
        assert!(give(&mut a, &edit).effective);
        assert!(give(&mut a, &gone).effective);
        // A Beto ese cambio le llega después, pero es anterior al suyo.
        assert!(!give(&mut b, &stale).effective);

        let expected = vec![(hex(&[1u8; 16]), "uno bis".to_string())];
        assert_eq!(board(&a), expected);
        assert_eq!(board(&b), expected);
        // El eliminado sigue constando como tal, para no resucitarlo.
        let removed = b.store.board(&log, &DM_CHANNEL, Some(&[[2; 16]])).unwrap();
        assert!(removed[0].deleted);
        // Un cambio posterior sí lo devuelve (deshacer el borrado).
        let (back, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(2, "dos"), 40)
            .unwrap();
        assert!(give(&mut b, &back).effective);
        assert_eq!(board(&b).len(), 2);
    }

    #[test]
    fn los_enlaces_se_recogen_con_su_vista_previa() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let send = |a: &mut Peer, payload: Payload, ts: u64| {
            a.store.append(&a.sk, &a.pq, log, payload, ts).unwrap().0.id
        };
        send(&mut a, message("sin nada"), 10);
        let first = send(
            &mut a,
            message("mira https://ejemplo.org/a y https://otro.es"),
            11,
        );
        send(&mut a, message("la receta: https://cocina.es/paella"), 12);
        let urls = |a: &Peer, q: &str| -> Vec<String> {
            a.store
                .links(&log, &DM_CHANNEL, &a.id, q, None, 10)
                .unwrap()
                .into_iter()
                .map(|l| l.link.url)
                .collect()
        };
        assert_eq!(
            urls(&a, ""),
            [
                "https://cocina.es/paella",
                "https://ejemplo.org/a",
                "https://otro.es"
            ]
        );
        assert_eq!(urls(&a, "RECETA"), ["https://cocina.es/paella"]);
        assert_eq!(a.store.media_counts(&log, &DM_CHANNEL).unwrap().links, 3);
        // Una página no parte los enlaces de un mismo mensaje.
        let page = a
            .store
            .links(&log, &DM_CHANNEL, &a.id, "", Some(12), 1)
            .unwrap();
        assert_eq!(page.len(), 2);

        // La vista previa llega después, de quien escribió el mensaje, y
        // solo vale para enlaces que están en él.
        let preview = |url: &str, title: &str| LinkPreview {
            url: url.into(),
            title: title.into(),
            description: "Descripción".into(),
            site: "Ejemplo".into(),
            image: Vec::new(),
        };
        send(
            &mut a,
            Payload::Links {
                target: first,
                previews: vec![
                    preview("https://ejemplo.org/a", "Página de ejemplo"),
                    preview("https://ajeno.es", "No está en el mensaje"),
                ],
            },
            13,
        );
        let view = a.store.message_view(&log, &first, &a.id).unwrap().unwrap();
        assert_eq!(view.links.len(), 1);
        assert_eq!(view.links[0].title, "Página de ejemplo");
        assert_eq!(view.links[0].host, "ejemplo.org");
        assert_eq!(urls(&a, "pagina de ejemplo"), ["https://ejemplo.org/a"]);

        // Al editar, el enlace que sigue conserva su vista previa.
        send(
            &mut a,
            Payload::Edit {
                target: first,
                text: "mejor solo https://ejemplo.org/a".into(),
            },
            14,
        );
        let view = a.store.message_view(&log, &first, &a.id).unwrap().unwrap();
        assert_eq!(view.links.len(), 1);
        assert_eq!(urls(&a, "").len(), 2);

        // Una base anterior a esta pestaña recoge los enlaces al abrirse.
        a.store
            .db
            .execute_batch("DELETE FROM links; DELETE FROM meta WHERE key = 'links_indexed_2';")
            .unwrap();
        let path = a.dir.path().join("t.db");
        drop(a.store);
        a.store = Store::open(&path, None).unwrap();
        assert_eq!(urls(&a, "").len(), 2);

        // Al borrar el mensaje desaparecen sus enlaces.
        send(&mut a, Payload::Delete { target: first }, 15);
        assert_eq!(urls(&a, ""), ["https://cocina.es/paella"]);
    }

    #[test]
    fn los_adjuntos_se_listan_por_tipo_y_se_buscan() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let attach = |name: &str, mime: &str, text: &str| Payload::File {
            channel: DM_CHANNEL,
            text: text.into(),
            reply_to: None,
            file: FileRef {
                id: rand::random(),
                key: rand::random(),
                name: name.into(),
                mime: mime.into(),
                size: 10,
                thumb: Vec::new(),
                width: 0,
                height: 0,
            },
        };
        let sent = [
            attach("playa.jpg", "image/jpeg", "vacaciones"),
            message("sin adjunto"),
            attach("Cóndor.png", "image/png", ""),
            attach("clip.mp4", "video/mp4", ""),
            attach("informe.pdf", "application/pdf", "el del cóndor"),
        ];
        for (i, payload) in sent.into_iter().enumerate() {
            a.store
                .append(&a.sk, &a.pq, log, payload, 10 + i as u64)
                .unwrap();
        }
        let list = |kind: &str, q: &str, before, limit| -> Vec<String> {
            a.store
                .media(&log, &DM_CHANNEL, &a.id, kind, q, before, limit)
                .unwrap()
                .into_iter()
                .map(|m| m.file.unwrap().name)
                .collect()
        };
        assert_eq!(list("image", "", None, 10), ["Cóndor.png", "playa.jpg"]);
        assert_eq!(list("image", "", None, 1), ["Cóndor.png"]);
        assert_eq!(list("image", "", Some(12), 10), ["playa.jpg"]);
        assert_eq!(list("video", "", None, 10), ["clip.mp4"]);
        assert_eq!(list("file", "", None, 10), ["informe.pdf"]);
        // Por nombre, por el texto que lo acompaña, sin acentos.
        assert_eq!(list("image", "condor", None, 10), ["Cóndor.png"]);
        assert_eq!(list("image", "VACACIONES", None, 10), ["playa.jpg"]);
        assert_eq!(list("file", "condor", None, 10), ["informe.pdf"]);
        assert!(list("video", "condor", None, 10).is_empty());

        let counts = a.store.media_counts(&log, &DM_CHANNEL).unwrap();
        assert_eq!((counts.images, counts.videos, counts.files), (2, 1, 1));

        // Contar no lee los mensajes: le basta el índice.
        let plan: String = a
            .store
            .db
            .query_row(
                "EXPLAIN QUERY PLAN SELECT file_kind, COUNT(*) FROM messages
                 WHERE log = ?1 AND channel = ?2 AND file_kind IS NOT NULL GROUP BY file_kind",
                params![log, DM_CHANNEL],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("COVERING INDEX messages_media"), "{plan}");

        // Una base anterior a la columna la recibe rellena al abrirse.
        a.store
            .db
            .execute_batch(
                "DROP INDEX messages_media;
                 ALTER TABLE messages DROP COLUMN file_kind;",
            )
            .unwrap();
        let Peer { store, dir, .. } = a;
        drop(store);
        let store = Store::open(&dir.path().join("t.db"), None).unwrap();
        let counts = store.media_counts(&log, &DM_CHANNEL).unwrap();
        assert_eq!((counts.images, counts.videos, counts.files), (2, 1, 1));
    }

    #[test]
    fn se_busca_sin_acentos_y_se_salta_a_un_mensaje() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let texts = [
            "Qué CANCIÓN tan buena",
            "nada que ver",
            "otra cancion, peor",
            "fin",
        ];
        for (i, text) in texts.iter().enumerate() {
            a.store
                .append(&a.sk, &a.pq, log, message(text), 10 + i as u64)
                .unwrap();
        }
        let find = |q: &str, before, limit| -> Vec<String> {
            a.store
                .search(&log, &DM_CHANNEL, &a.id, q, before, limit)
                .unwrap()
                .into_iter()
                .map(|m| m.text)
                .collect()
        };
        // Del más reciente al más antiguo, sin mirar mayúsculas ni acentos.
        assert_eq!(find("canción", None, 10), [texts[2], texts[0]]);
        assert_eq!(find("CANCION que", None, 10), [texts[0]]);
        assert_eq!(find("cancion", None, 1), [texts[2]]);
        assert_eq!(find("cancion", Some(12), 10), [texts[0]]);
        assert!(find("   ", None, 10).is_empty());
        assert!(find("inexistente", None, 10).is_empty());

        let hit = a
            .store
            .search(&log, &DM_CHANNEL, &a.id, "nada", None, 1)
            .unwrap()
            .remove(0);
        let id: Id32 = data_encoding::HEXLOWER
            .decode(hit.id.as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        let around: Vec<String> = a
            .store
            .messages_from(&log, &DM_CHANNEL, &a.id, &id, 1)
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect();
        assert_eq!(around, texts);
        let tail = a
            .store
            .messages_from(&log, &DM_CHANNEL, &a.id, &id, 0)
            .unwrap();
        assert_eq!(tail.len(), 3);
    }

    #[test]
    fn lo_de_una_version_nueva_se_guarda_y_se_aplica_al_actualizar() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();
        let give = |b: &mut Peer, ev: &Event| {
            let event = Event::verify(ev.raw.clone()).expect("debe aceptarse");
            match b.store.ingest(&event, &b.id, 20).unwrap() {
                Ingest::Applied(applied) => applied,
                _ => panic!("debía guardarse"),
            }
        };

        let (first, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("uno"), 10)
            .unwrap();
        b.store
            .add_epoch(&log, &applied.new_epoch.unwrap(), 10)
            .unwrap();
        assert!(give(&mut b, &first).effective);

        // El segundo evento de Ana lleva un tipo de contenido que aquí no
        // existe (la variante 200), como si viniera de una versión futura.
        let mut body = postcard::to_stdvec(&(log, a.id, 2u64, 11u64)).unwrap();
        body.extend_from_slice(&[200, 1, 7, 7, 7]);
        let future = Event::verify(Event::sign_raw(&a.sk, &a.pq, None, body)).unwrap();
        assert_eq!(future.body.payload, Payload::Unknown);
        assert!(future.pq_ok(a.pq.public()));
        assert!(give(&mut a, &future).unknown);
        let applied = give(&mut b, &future);
        assert!(applied.unknown && !applied.effective);
        assert!(b.store.has_unknown().unwrap());

        // Lo que Ana escribe después sigue llegando.
        let (third, _) = a
            .store
            .append(&a.sk, &a.pq, log, message("tres"), 12)
            .unwrap();
        assert_eq!(third.body.seq, 3);
        assert!(give(&mut b, &third).effective);

        // Reintentar sin haber actualizado no cambia nada.
        b.store.retry_unknown(&b.id, 30).unwrap();
        assert!(b.store.has_unknown().unwrap());

        // Tras actualizar, ese contenido ya se entiende: aquí se simula
        // poniendo en su sitio un mensaje normal.
        let known = postcard::to_stdvec(&EventBody {
            log,
            author: AuthorId(a.id),
            seq: 2,
            ts: 11,
            payload: message("dos"),
        })
        .unwrap();
        b.store
            .db
            .execute(
                "UPDATE events SET body = ?1 WHERE id = ?2",
                params![known, future.id],
            )
            .unwrap();
        b.store.retry_unknown(&b.id, 30).unwrap();
        assert!(!b.store.has_unknown().unwrap());
        let seen = b
            .store
            .messages(&log, &DM_CHANNEL, &b.id, None, 10)
            .unwrap();
        let mut texts: Vec<&str> = seen.iter().map(|m| m.text.as_str()).collect();
        texts.sort();
        assert_eq!(texts, ["dos", "tres", "uno"]);
        drop((a.dir, b.dir));
    }

    #[test]
    fn un_contenido_cifrado_no_vale_en_otro_sitio() {
        let (mut a, b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        let (event, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("hola"), 10)
            .unwrap();
        let key = applied.new_epoch.unwrap();
        let Payload::Sealed { data, .. } = &event.body.payload else {
            panic!("debía ir cifrado");
        };
        assert!(open_payload(&key, &log, &AuthorId(a.id), 1, data).is_some());
        // Otro número de secuencia, otro autor u otro registro.
        assert!(open_payload(&key, &log, &AuthorId(a.id), 2, data).is_none());
        assert!(open_payload(&key, &log, &AuthorId(b.id), 1, data).is_none());
        assert!(open_payload(&key, &b.id, &AuthorId(a.id), 1, data).is_none());
    }

    #[test]
    fn firmas_post_cuanticas_y_clave_fijada() {
        let (mut a, mut b, mut x) = (peer(), peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        let (event, _) = a
            .store
            .append(&a.sk, &a.pq, log, message("hola"), 10)
            .unwrap();

        // Un evento solo vale con la firma post-cuántica de su autor.
        assert!(event.pq_ok(a.pq.public()));
        assert!(!event.pq_ok(x.pq.public()));
        let mut forged = event.clone();
        forged.raw.pq_sig = pq_sign_event(&x.pq, &forged.raw.body);
        assert!(Event::verify(forged.raw.clone()).is_some());
        assert!(!forged.pq_ok(a.pq.public()));

        // El primer perfil fija la clave post-cuántica de Ana para Beto.
        let profile = |pq: &PqSigner, ts| {
            SignedProfile::create(&a.sk, pq, "Ana".into(), None, 0, String::new(), ts)
        };
        let real = profile(&a.pq, 100);
        assert!(real.is_valid());
        assert_eq!(b.store.upsert_profile(&real).unwrap(), (true, true));
        assert_eq!(
            b.store.pq_key(&a.id).unwrap().as_deref(),
            Some(a.pq.public())
        );

        // Otro perfil más reciente con otra clave se rechaza, aunque lleve
        // la firma clásica de Ana.
        let swapped = profile(&x.pq, 200);
        assert!(swapped.is_valid());
        assert_eq!(b.store.upsert_profile(&swapped).unwrap(), (false, false));
        assert_eq!(
            b.store.upsert_profile(&profile(&a.pq, 300)).unwrap(),
            (true, false)
        );

        // Un perfil alterado deja de ser válido.
        let mut altered = profile(&a.pq, 400);
        altered.name = "Otra".into();
        assert!(!altered.is_valid());
        let mut unsigned = profile(&a.pq, 400);
        unsigned.pq_sig = swapped.pq_sig.clone();
        assert!(!unsigned.is_valid());

        // La huella del código de contacto manda sobre el primer perfil.
        assert!(
            x.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(x.pq.public()))
                .unwrap()
        );
        assert_eq!(x.store.upsert_profile(&real).unwrap(), (false, false));
        assert!(
            !b.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(x.pq.public()))
                .unwrap()
        );
        assert!(
            b.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(a.pq.public()))
                .unwrap()
        );
    }

    #[test]
    fn mis_eventos_antiguos_reciben_firma_post_cuantica() {
        let (mut a, b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        a.store
            .append(&a.sk, &a.pq, log, message("antiguo"), 10)
            .unwrap();
        a.store
            .db
            .execute("UPDATE events SET pq_sig = NULL", [])
            .unwrap();
        assert!(a.store.events_after(&log, &[]).unwrap().is_empty());

        a.store.resign_own(&DeviceId(a.id), &a.pq).unwrap();
        let events = a.store.events_after(&log, &[]).unwrap();
        assert_eq!(events.len(), 1);
        assert!(
            Event::verify(events[0].clone())
                .unwrap()
                .pq_ok(a.pq.public())
        );
    }

    #[test]
    fn el_canal_de_video_es_de_voz_para_una_version_anterior() {
        let (mut a, mut b) = (peer(), peer());
        let nonce = [5u8; 16];
        let log = server_log_id(&a.id, &nonce);
        let (video, voz) = ([1u8; 16], [2u8; 16]);
        b.store.add_pending_join(&log, &[0u8; 16], &a.id, true, &[]).unwrap();
        let payloads = [
            Payload::ServerCreate {
                name: "Amikos".into(),
                nonce,
            },
            Payload::MemberAdd { member: b.id },
            Payload::VoiceChannelCreate {
                channel: video,
                name: "Cámaras".into(),
            },
            Payload::ChannelVideo { channel: video },
            Payload::VoiceChannelCreate {
                channel: voz,
                name: "Voz".into(),
            },
            Payload::ChannelRename {
                channel: video,
                name: "Caras".into(),
            },
            Payload::ChannelOrder {
                channels: vec![voz, video],
            },
        ];
        for (i, payload) in payloads.into_iter().enumerate() {
            let (event, applied) = a
                .store
                .append(&a.sk, &a.pq, log, payload, 10 + i as u64)
                .unwrap();
            assert!(applied.effective);
            // Beto tiene una versión que no conoce los canales de vídeo.
            let mut event = Event::verify(event.raw).unwrap();
            let newer = matches!(event.body.payload, Payload::ChannelVideo { .. });
            if newer {
                event.body.payload = Payload::Unknown;
            }
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 50).unwrap() else {
                panic!("debía guardarse");
            };
            assert_eq!(applied.unknown, newer);
        }
        let list = |store: &Store| -> Vec<(String, &str)> {
            let channels = store.channels(&log).unwrap();
            channels.into_iter().map(|c| (c.name, c.kind)).collect()
        };
        let now = [("Voz".to_string(), "voice"), ("Caras".to_string(), "video")];
        assert_eq!(list(&a.store), now);
        // Para Beto es uno de voz, con su nombre y su sitio, y puede entrar.
        let before = [("Voz".to_string(), "voice"), ("Caras".to_string(), "voice")];
        assert_eq!(list(&b.store), before);
        assert!(b.store.is_voice_channel(&log, &video).unwrap());

        // Al actualizar, la base recibe la columna y el canal pasa a vídeo.
        b.store
            .db
            .execute_batch("ALTER TABLE channels DROP COLUMN video;")
            .unwrap();
        let Peer { store, dir, id, .. } = b;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(list(&store), before);
        store.retry_unknown(&id, 60).unwrap();
        assert_eq!(list(&store), now);
        assert!(!store.has_unknown().unwrap());

        // Un canal de texto no se convierte, ni nadie sin permiso lo hace.
        let texto = [3u8; 16];
        let create = Payload::ChannelCreate {
            channel: texto,
            name: "general".into(),
        };
        a.store.append(&a.sk, &a.pq, log, create, 70).unwrap();
        let (_, applied) = a
            .store
            .append(&a.sk, &a.pq, log, Payload::ChannelVideo { channel: texto }, 71)
            .unwrap();
        assert!(!applied.effective);
        assert_eq!(a.store.channels(&log).unwrap()[2].kind, "text");
    }

    #[test]
    fn una_skill_es_un_articulo_para_una_version_anterior() {
        let (mut a, mut b) = (peer(), peer());
        let nonce = [6u8; 16];
        let log = server_log_id(&a.id, &nonce);
        let channel = [1u8; 16];
        b.store.add_pending_join(&log, &[0u8; 16], &a.id, true, &[]).unwrap();
        // Lo que escribe Ana le llega a Beto, que no conoce las skills: lo
        // que hay dentro de lo cifrado no lo sabe leer.
        let send = |a: &mut Peer, b: &mut Peer, payload: Payload, ts: u64| -> Id32 {
            let newer = matches!(payload, Payload::WikiSkill { .. });
            let (event, applied) = a.store.append(&a.sk, &a.pq, log, payload, ts).unwrap();
            assert!(applied.effective);
            if let Some(key) = applied.new_epoch {
                b.store.add_epoch(&log, &key, ts).unwrap();
            }
            let mut event = Event::verify(event.raw).unwrap();
            if newer {
                event.body.payload = Payload::Unknown;
            }
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 90).unwrap() else {
                panic!("debía guardarse");
            };
            assert_eq!(applied.unknown, newer);
            event.id
        };
        let name = "Amikos".to_string();
        send(&mut a, &mut b, Payload::ServerCreate { name, nonce }, 10);
        let member = b.id;
        send(&mut a, &mut b, Payload::MemberAdd { member }, 11);
        let name = "general".to_string();
        send(&mut a, &mut b, Payload::ChannelCreate { channel, name }, 12);
        let add = |title: &str, body: &str| Payload::WikiAdd {
            channel,
            title: title.into(),
            body: body.into(),
        };
        let skill = |target: Id32, lead: &str, trail: &str| Payload::WikiSkill {
            target,
            lead: lead.into(),
            trail: trail.into(),
        };
        let article = send(&mut a, &mut b, add("Normas", "Sé amable."), 13);
        let target = send(&mut a, &mut b, add("Revisar", "uno"), 14);
        send(&mut a, &mut b, skill(target, "\n", "  \n"), 15);
        let edit = Payload::WikiEdit {
            target,
            title: "Revisar".into(),
            body: "dos".into(),
        };
        send(&mut a, &mut b, edit, 16);
        send(&mut a, &mut b, skill(target, "", "\n"), 17);

        let seen = |store: &Store, id: &Id32| {
            let view = store.wiki_article(&log, id, &[0u8; 32]).unwrap().unwrap();
            (view.kind, view.body)
        };
        assert_eq!(seen(&a.store, &target), ("skill", "dos\n".into()));
        assert_eq!(seen(&b.store, &target), ("article", "dos".into()));

        // Al actualizar, la base recibe las columnas y la skill lo es.
        b.store
            .db
            .execute_batch(
                "ALTER TABLE wiki DROP COLUMN skill;
                 ALTER TABLE wiki DROP COLUMN lead;
                 ALTER TABLE wiki DROP COLUMN trail;",
            )
            .unwrap();
        let Peer { store, dir, id, .. } = b;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(seen(&store, &target), ("article", "dos".into()));
        store.retry_unknown(&id, 95).unwrap();
        assert!(!store.has_unknown().unwrap());
        assert_eq!(seen(&store, &target), ("skill", "dos\n".into()));
        // Lo que ya era un artículo lo sigue siendo.
        assert_eq!(seen(&store, &article), ("article", "Sé amable.".into()));
        // Alrededor del texto no caben más que espacios.
        let (_, applied) = a
            .store
            .append(&a.sk, &a.pq, log, skill(target, "cuela", ""), 18)
            .unwrap();
        assert!(!applied.effective);
        // Nadie convierte en skill lo de otro.
        let sneaky = apply_content(
            &a.store.db.transaction().unwrap(),
            &log,
            &id,
            &[9u8; 32],
            &skill(article, "", ""),
            true,
            19,
            19,
            (&AuthorId(id), 9),
        );
        assert!(matches!(sneaky, Ok(Outcome::Ignored)));
    }

    fn orders<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
        if items.is_empty() {
            return vec![vec![]];
        }
        let mut out = Vec::new();
        for i in 0..items.len() {
            let mut rest = items.to_vec();
            let x = rest.remove(i);
            for mut tail in orders(&rest) {
                tail.insert(0, x.clone());
                out.push(tail);
            }
        }
        out
    }

    /// Beto, con su primer equipo y dos más, y lo que firma cada uno.
    struct Family {
        /// El primero, y los otros dos.
        all: [Peer; 3],
        claims: Vec<SignedClaim>,
    }

    impl Family {
        fn new() -> Family {
            let all = [peer(), peer(), peer()];
            let mut claims = vec![SignedClaim::root(all[0].signer(), &root(1))];
            for o in &all[1..] {
                claims.push(SignedClaim::device(&all[0].id, root(1).signer(), o.signer(), 5));
            }
            Family { all, claims }
        }

        fn beto(&self) -> Id32 {
            self.all[0].id
        }

        /// El que entienden todas las versiones.
        fn old(&self, name: &str, avatar: Option<Id32>, ts: u64) -> SignedProfile {
            let first = &self.all[0];
            SignedProfile::create(&first.sk, &first.pq, name.into(), avatar, 0, String::new(), ts)
        }

        fn body(&self, n: usize, name: &str, avatar: Option<Id32>, ts: u64) -> ProfileBody {
            ProfileBody {
                person: self.beto(),
                device: DeviceId(self.all[n].id),
                pin: pq_pin(self.all[n].pq.public()),
                ts,
                name: name.into(),
                avatar,
                status: 0,
                status_text: String::new(),
            }
        }

        fn sign(&self, n: usize, body: &ProfileBody) -> DeviceProfile {
            DeviceProfile::create(&self.all[n].sk, &self.all[n].pq, body)
        }

        fn by(&self, n: usize, name: &str, ts: u64) -> DeviceProfile {
            self.sign(n, &self.body(n, name, None, ts))
        }

        fn gone(&self, n: usize) -> SignedClaim {
            let device = DeviceId(self.all[n].id);
            SignedClaim::revoke(&self.beto(), root(1).signer(), device, None, 9)
        }

        /// Alguien que ya sabe qué equipos tiene.
        fn friend(&self) -> Peer {
            let mut ana = peer();
            let me = ana.id;
            for c in &self.claims {
                assert!(matches!(ana.store.learn_claim(c, &me, &me).unwrap(), Learned::New { .. }));
            }
            ana
        }
    }

    #[derive(Clone)]
    enum Step {
        Old(SignedProfile),
        New(DeviceProfile),
        Gone(SignedClaim),
    }

    fn take(p: &mut Peer, step: &Step) {
        let me = p.id;
        match step {
            Step::Old(x) => drop(p.store.upsert_profile(x).unwrap()),
            Step::New(x) => drop(p.store.upsert_device_profile(x, 1000).unwrap()),
            Step::Gone(x) => drop(p.store.learn_claim(x, &me, &me).unwrap()),
        }
    }

    #[test]
    fn el_perfil_que_se_ve_no_depende_del_orden() {
        let f = Family::new();
        let beto = f.beto();
        let name = |p: &Peer| p.store.own_profile(&beto).unwrap().name;
        let (uno, dos, tres) = (f.by(0, "uno", 100), f.by(1, "dos", 200), f.by(2, "tres", 150));
        let first_of = |a: usize, b: usize| f.all[a].id < f.all[b].id;
        // Gana el más reciente; si es de un equipo de baja, el siguiente. Y
        // lo mismo si el que se da de baja es el primero. El viejo no cuenta,
        // diga lo que diga, en cuanto hay uno nuevo.
        let cases = [
            (vec![Step::New(uno.clone()), Step::New(dos.clone()), Step::New(tres.clone())], "dos"),
            (
                vec![
                    Step::New(uno.clone()),
                    Step::New(dos.clone()),
                    Step::New(tres.clone()),
                    Step::Gone(f.gone(1)),
                ],
                "tres",
            ),
            (
                vec![Step::New(f.by(0, "último", 300)), Step::New(tres.clone()), Step::Gone(f.gone(0))],
                "tres",
            ),
            (vec![Step::Old(f.old("uno", None, 100)), Step::Gone(f.gone(0))], ""),
            // Dos a la vez: el del equipo de clave menor.
            (
                vec![Step::New(f.by(1, "x", 200)), Step::New(f.by(2, "y", 200))],
                if first_of(1, 2) { "x" } else { "y" },
            ),
            // Y el mismo equipo con dos a la misma hora.
            (vec![Step::New(f.by(1, "a", 200)), Step::New(f.by(1, "b", 200))], "b"),
            // El primero firmó para las versiones publicadas el nombre que
            // puso el ladrón: al darlo de baja no reaparece.
            (
                vec![
                    Step::New(uno.clone()),
                    Step::New(dos.clone()),
                    Step::Old(f.old("dos", None, 900)),
                    Step::Gone(f.gone(1)),
                ],
                "uno",
            ),
            // Tampoco si el ladrón firma lo mismo y a la misma hora que el
            // auténtico: ese sigue valiendo.
            (
                vec![Step::New(uno.clone()), Step::New(f.by(1, "uno", 100)), Step::Gone(f.gone(1))],
                "uno",
            ),
        ];
        for (n, (steps, expected)) in cases.iter().enumerate() {
            for order in orders(steps) {
                let mut ana = f.friend();
                for step in &order {
                    take(&mut ana, step);
                }
                assert_eq!(name(&ana), *expected, "caso {n}");
            }
        }
        // Quien solo conoció el del ladrón no vuelve al viejo, que lo copia.
        let mut ana = f.friend();
        for step in [Step::New(dos), Step::Old(f.old("dos", None, 900)), Step::Gone(f.gone(1))] {
            take(&mut ana, &step);
        }
        assert_eq!(name(&ana), "");
        assert!(ana.store.kept_profile(&beto).unwrap().is_some_and(|(p, dudoso)| p.name == "dos" && dudoso));
        take(&mut ana, &Step::New(tres));
        assert!(ana.store.kept_profile(&beto).unwrap().is_some_and(|(p, dudoso)| p.name == "tres" && !dudoso));
        // Lo que paso a otros: el viejo tal como se firmó, y de los nuevos
        // solo los que valen.
        let me = ana.id;
        let log = [7u8; 32];
        for m in [me, beto] {
            ana.store.db.execute("INSERT INTO members(log, member) VALUES(?1, ?2)", params![log, m]).unwrap();
        }
        let first = ana.store.profiles_for(&me, &me).unwrap();
        assert!(first.iter().all(SignedProfile::is_valid));
        assert_eq!(first.iter().find(|p| p.id == beto).unwrap().name, "dos");
        let rest = ana.store.device_profiles_for(&me, &me).unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].1.body().unwrap().name, "tres");
        assert!(rest[0].1.signed_by(&DeviceId(f.all[2].id), f.all[2].pq.public()));
    }

    #[test]
    fn no_se_acepta_un_perfil_que_no_sea_de_un_equipo_suyo() {
        let f = Family::new();
        let beto = f.beto();
        let mut ana = f.friend();
        let good = f.by(1, "dos", 200);
        let mut bad = vec![];
        // Cambiar cualquier cosa lo estropea.
        let mut with = |change: &dyn Fn(&mut ProfileBody)| {
            let mut b = good.body().unwrap();
            change(&mut b);
            bad.push(DeviceProfile { body: postcard::to_stdvec(&b).unwrap(), ..good.clone() });
        };
        with(&|b| b.name = "otro".into());
        with(&|b| b.ts += 1);
        with(&|b| b.avatar = Some([1; 32]));
        with(&|b| b.status = 1);
        with(&|b| b.status_text = "x".into());
        with(&|b| b.pin = [1; 32]);
        with(&|b| b.person = f.all[2].id);
        with(&|b| b.device = DeviceId(f.all[2].id));
        with(&|b| b.device = DeviceId(beto));
        let mut flip = good.clone();
        flip.pq_sig[0] ^= 1;
        bad.push(flip);
        let mut flip = good.clone();
        flip.sig[0] ^= 1;
        bad.push(flip);
        // De un desconocido, para otra persona y con otra clave post-cuántica.
        let extra = peer();
        let mut b = f.body(1, "malo", None, 200);
        b.device = DeviceId(extra.id);
        b.pin = pq_pin(extra.pq.public());
        bad.push(DeviceProfile::create(&extra.sk, &extra.pq, &b));
        let mut b = f.body(1, "malo", None, 200);
        b.person = [3; 32];
        bad.push(f.sign(1, &b));
        let mut b = f.body(1, "malo", None, 200);
        b.pin = pq_pin(extra.pq.public());
        bad.push(DeviceProfile::create(&f.all[1].sk, &extra.pq, &b));
        // Un nombre o una hora que no valen, o demasiado grande.
        bad.push(f.by(1, "", 200));
        bad.push(f.by(1, "futuro", 1001 + 2 * PROFILE_AHEAD_MS));
        bad.push(f.by(1, "último", u64::MAX));
        bad.push(f.by(1, "último", i64::MAX as u64));
        let sign_raw = |body: Vec<u8>| {
            let signed = [b"friendzz-device-profile-v1".as_slice(), &body].concat();
            DeviceProfile {
                sig: f.all[1].sk.sign(&signed).to_bytes().to_vec(),
                pq_sig: f.all[1].pq.sign(&signed),
                body,
            }
        };
        let padded = |n: usize| [good.body.clone(), vec![7; n]].concat();
        bad.push(sign_raw(padded(crate::event::MAX_PROFILE_BYTES)));
        bad.push(DeviceProfile { body: vec![], ..good.clone() });
        // Firmado como si fuera otra cosa.
        let one = f.old("dos", None, 200);
        bad.push(DeviceProfile { sig: one.sig, pq_sig: one.pq_sig, ..good.clone() });
        for (n, p) in bad.iter().enumerate() {
            assert!(ana.store.upsert_device_profile(p, 1000).unwrap().is_none(), "{n}");
        }
        let rows = |s: &Store| -> i64 {
            s.db.query_row("SELECT COUNT(*) FROM device_profiles", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(rows(&ana.store), 0);
        // Los buenos sí, y solo se guarda el último de cada equipo.
        for ts in 200..210 {
            assert_eq!(ana.store.upsert_device_profile(&f.by(1, "dos", ts), 1000).unwrap(), Some(beto));
        }
        assert!(ana.store.upsert_device_profile(&good, 1000).unwrap().is_none(), "uno anterior");
        assert_eq!(rows(&ana.store), 1);
        // Con algo detrás que aún no existe, vale y se reenvía intacto.
        let mut more = postcard::to_stdvec(&f.body(1, "con más", None, 300)).unwrap();
        more.extend([1, 2, 3]);
        let more = sign_raw(more);
        assert_eq!(ana.store.upsert_device_profile(&more, 1000).unwrap(), Some(beto));
        assert_eq!(ana.store.own_profile(&beto).unwrap().name, "con más");
        assert_eq!(ana.store.device_profiles_for(&beto, &beto).unwrap()[0].1, more);
        // De un equipo de baja ya no.
        let me = ana.id;
        ana.store.learn_claim(&f.gone(1), &me, &me).unwrap();
        assert!(ana.store.upsert_device_profile(&f.by(1, "ladrón", 900), 1000).unwrap().is_none());
        assert_eq!(ana.store.own_profile(&beto).unwrap().name, "");
        // Del primero, solo si se sabe su principal.
        let mut eva = peer();
        assert!(eva.store.upsert_device_profile(&f.by(0, "uno", 100), 1000).unwrap().is_none());
        eva.store.learn_claim(&f.claims[0], &me, &me).unwrap();
        assert!(eva.store.upsert_device_profile(&f.by(0, "uno", 100), 1000).unwrap().is_some());
    }

    #[test]
    fn un_reloj_adelantado_no_se_queda_con_el_perfil() {
        let f = Family::new();
        let beto = f.beto();
        let now = now_ms();
        let d = |n: usize| DeviceId(f.all[n].id);
        let name = |s: &Store| s.own_profile(&beto).unwrap().name;
        // El ladrón firma con todo el adelanto que se le permite: el siguiente
        // cambio de verdad le gana.
        let mut ana = f.friend();
        ana.store.upsert_device_profile(&f.by(1, "ladrón", now + PROFILE_AHEAD_MS), now).unwrap().unwrap();
        let ts = ana.store.next_profile_ts(&beto, &d(2), now + 5).unwrap();
        assert!(ts <= now + 5 + PROFILE_AHEAD_MS);
        ana.store.upsert_device_profile(&f.by(2, "bueno", ts), now + 5).unwrap().unwrap();
        assert_eq!(name(&ana.store), "bueno");
        // A quien tiene el reloj un poco atrasado le parece demasiado pronto:
        // lo guarda y lo enseña a su hora.
        let mut eva = f.friend();
        let late = now - 60_000;
        eva.store.upsert_device_profile(&f.by(0, "uno", now - 100), late).unwrap().unwrap();
        eva.store.upsert_device_profile(&f.by(2, "bueno", ts), late).unwrap().unwrap();
        assert_eq!(name(&eva.store), "uno");
        assert!(eva.store.show_due_profiles(late + 1000).unwrap().is_empty());
        assert_eq!(eva.store.show_due_profiles(now + 5).unwrap(), [beto]);
        assert_eq!(name(&eva.store), "bueno");
        assert!(eva.store.show_due_profiles(now + 5).unwrap().is_empty());
        // El viejo del primero, con una fecha disparatada, no manda sobre los
        // nuevos, y el suyo para las versiones publicadas sigue pudiendo salir.
        for crazy in [now * 20, i64::MAX as u64 - 5] {
            let mut ana = f.friend();
            ana.store.upsert_profile(&f.old("año 3000", None, crazy)).unwrap();
            assert_eq!(name(&ana.store), "año 3000");
            assert_eq!(ana.store.next_profile_ts(&beto, &d(0), now).unwrap(), now);
            ana.store.upsert_device_profile(&f.by(0, "normal", now), now).unwrap().unwrap();
            assert_eq!(name(&ana.store), "normal");
            assert_eq!(ana.store.mirror(&beto, now).unwrap().unwrap().1, crazy + 1);
        }
        // Con el reloj atrasado también se puede cambiar; y quien firmó con él
        // adelantado, también al ponerlo en hora.
        let mut ana = f.friend();
        ana.store.upsert_device_profile(&f.by(1, "x", now), now).unwrap().unwrap();
        assert_eq!(ana.store.next_profile_ts(&beto, &d(2), now - 100).unwrap(), now + 1);
        let ahead = now + PROFILE_AHEAD_MS + 50;
        ana.store.upsert_device_profile(&f.by(1, "adelantado", ahead), now).unwrap().unwrap();
        assert_eq!(name(&ana.store), "");
        let ts = ana.store.next_profile_ts(&beto, &d(1), now).unwrap();
        assert_eq!(ts, ahead + 1);
        assert!(ana.store.upsert_device_profile(&f.by(1, "en hora", ts), now).unwrap().is_some());
    }

    #[test]
    fn de_los_demas_solo_se_guarda_la_foto_que_se_ve() {
        let f = Family::new();
        let beto = f.beto();
        let (a, b) = ([1u8; 32], [2u8; 32]);
        let mut ana = f.friend();
        ana.store.upsert_device_profile(&f.sign(0, &f.body(0, "uno", Some(a), 100)), 1000).unwrap();
        ana.store.upsert_device_profile(&f.sign(1, &f.body(1, "dos", Some(b), 200)), 1000).unwrap();
        let me = ana.id;
        assert_eq!(ana.store.missing_blobs(&me).unwrap(), [b]);
        // En mi cuenta, las dos.
        let mut all = ana.store.missing_blobs(&beto).unwrap();
        all.sort();
        assert_eq!(all, [a, b]);
        for hash in [a, b] {
            ana.store.put_blob(&hash, b"x").unwrap();
        }
        assert_eq!(ana.store.gc_blobs(&beto).unwrap(), 0);
        assert_eq!(ana.store.gc_blobs(&me).unwrap(), 1);
        ana.store.learn_claim(&f.gone(1), &me, &me).unwrap();
        assert_eq!(ana.store.missing_blobs(&me).unwrap(), [a]);
    }

    /// Quien solo tiene un equipo no nota nada, aunque ya tenga principal: ni
    /// otra firma ni nada nuevo guardado.
    #[test]
    fn con_un_solo_equipo_el_perfil_es_el_de_siempre() {
        let (mut ana, beto) = (peer(), peer());
        let me = ana.id;
        ana.store.learn_claim(&SignedClaim::root(beto.signer(), &root(1)), &me, &me).unwrap();
        for (name, ts) in [("uno", 100), ("dos", 200)] {
            let p = SignedProfile::create(&beto.sk, &beto.pq, name.into(), None, 0, String::new(), ts);
            ana.store.upsert_profile(&p).unwrap();
            assert_eq!(ana.store.profiles_for(&ana.id, &beto.id).unwrap(), [p]);
        }
        for table in ["device_profiles", "first_profiles"] {
            let n: i64 = ana
                .store
                .db
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0);
        }
        assert!(!ana.store.many_devices(&beto.id).unwrap());
        assert!(ana.store.unsigned_first(&beto.id).unwrap().is_none());
        assert!(ana.store.mirror(&beto.id, 1000).unwrap().is_none());
    }

    /// Los borradores como (sitio, texto), para comparar.
    fn drafts_of(store: &Store) -> Vec<(Option<String>, Option<String>, Option<String>, Option<String>, String)> {
        store
            .drafts()
            .unwrap()
            .into_iter()
            .map(|d| (d.chat, d.channel, d.thread, d.kind, d.text))
            .collect()
    }

    #[test]
    fn cada_borrador_tiene_su_sitio() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.db");
        let key = [9u8; 32];
        let mut store = Store::open(&path, Some(&key)).unwrap();
        let me = *store.secret_key().unwrap().public().as_bytes();
        let log = store.ensure_dm(&me, &[2u8; 32], 1).unwrap();
        // Mensajes de los que cuelgan conversaciones.
        for id in [[3u8; 32], [4u8; 32]] {
            store
                .db
                .execute(
                    "INSERT INTO messages(id, log, channel, author, ts, text)
                     VALUES(?1, ?2, ?3, ?4, 1, 'raíz')",
                    params![id, log, DM_CHANNEL, me],
                )
                .unwrap();
        }
        // Todas las combinaciones: ninguna pisa a otra.
        let mut places = vec![DraftPlace { kind: Some("profile"), ..Default::default() }];
        for channel in [None, Some([1u8; 16]), Some([5u8; 16])] {
            for thread in [None, Some([3u8; 32]), Some([4u8; 32])] {
                for kind in [None, Some("skill"), Some("article")] {
                    places.push(DraftPlace { log: Some(log), channel, thread, kind });
                }
            }
        }
        // Un chat con el que aún no se ha hablado.
        places.push(DraftPlace { log: Some([8u8; 32]), ..Default::default() });
        for round in ["uno", "secreto"] {
            for (n, place) in places.iter().enumerate() {
                let text = format!("{round} {n}");
                store.set_draft(place, &text, n as u32, Some(&[7u8; 32])).unwrap();
            }
            let saved = store.drafts().unwrap();
            assert_eq!(saved.len(), places.len());
            for (n, (d, p)) in saved.iter().zip(&places).enumerate() {
                assert_eq!(d.chat, p.log.map(|id| hex(&id)));
                assert_eq!(d.channel, p.channel.map(|id| hex(&id)));
                assert_eq!(d.thread, p.thread.map(|id| hex(&id)));
                assert_eq!(d.kind.as_deref(), p.kind);
                assert_eq!((d.text.clone(), d.caret), (format!("{round} {n}"), n as u32));
                assert_eq!(d.reply_to, Some(hex(&[7u8; 32])));
            }
        }
        // Al sustituirlo también cambia a qué responde.
        store.set_draft(&places[1], "sin respuesta", 0, None).unwrap();
        assert_eq!(store.drafts().unwrap()[1].reply_to, None);
        // Sin texto desaparece el suyo y ninguno más.
        store.set_draft(&places[0], "", 0, None).unwrap();
        store.set_draft(&places[5], "", 3, Some(&[7u8; 32])).unwrap();
        store.set_draft(&places[5], "", 0, None).unwrap();
        let saved = drafts_of(&store);
        assert_eq!(saved.len(), places.len() - 2);
        assert!(saved.iter().all(|d| d.4 != "secreto 0" && d.4 != "secreto 5"));
        // No son eventos: no hay nada que firmar ni que enviar.
        let events: i64 = store
            .db
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(events, 0);
        // Siguen al volver a abrir, y en el disco no se leen.
        drop(store);
        for file in std::fs::read_dir(dir.path()).unwrap() {
            assert!(!contains(&std::fs::read(file.unwrap().path()).unwrap(), b"secreto"));
        }
        assert_eq!(drafts_of(&Store::open(&path, Some(&key)).unwrap()), saved);
    }

    #[test]
    fn una_base_sin_borradores_se_abre_con_todo() {
        let mut a = peer();
        let log = a.store.ensure_dm(&a.id, &[2u8; 32], 1).unwrap();
        a.store.append(&a.sk, &a.pq, log, message("hola"), 10).unwrap();
        a.store.set_setting("x", Some("y")).unwrap();
        a.store.db.execute_batch("DROP TABLE drafts").unwrap();
        let Peer { store, dir, id, .. } = a;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(*store.secret_key().unwrap().public().as_bytes(), id);
        assert_eq!(store.setting("x").unwrap().as_deref(), Some("y"));
        let messages = store.messages(&log, &DM_CHANNEL, &id, None, 10).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "hola");
        assert!(store.drafts().unwrap().is_empty());
        let place = DraftPlace { log: Some(log), ..Default::default() };
        store.set_draft(&place, "a medias", 3, None).unwrap();
        assert_eq!(drafts_of(&store).len(), 1);
    }

    /// Escribe `payload` desde un equipo y se lo da a los demás con la clave
    /// para leerlo. Devuelve el evento y si tuvo efecto, igual en todos.
    fn share(from: usize, peers: &mut [Peer], log: Id32, payload: Payload, ts: u64) -> (Id32, bool) {
        let p = &mut peers[from];
        // Cada uno tiene lo de los demás: está al día.
        p.store.mark_caught_up(&log).unwrap();
        let (event, applied) = p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap();
        let effective = applied.effective;
        for (i, p) in peers.iter_mut().enumerate().filter(|(i, _)| *i != from) {
            if let Some(key) = applied.new_epoch {
                p.store.add_epoch(&log, &key, ts).unwrap();
            }
            let event = Event::verify(event.raw.clone()).unwrap();
            let Ingest::Applied(theirs) = p.store.ingest(&event, &p.id, ts).unwrap() else {
                panic!("el equipo {i} debía guardarlo");
            };
            assert_eq!(theirs.effective, effective, "equipo {i}");
        }
        (event.id, effective)
    }

    #[test]
    fn dos_equipos_son_una_sola_persona() {
        // Ana, y Beto en dos equipos: el segundo tiene su propia clave.
        let mut peers = [peer(), peer(), peer()];
        let (ana, beto) = (peers[0].id, peers[1].id);
        let second = DeviceId(peers[2].id);
        peers[2].id = beto;
        let cert = SignedClaim::device(&beto, root(1).signer(), peers[2].signer(), 5);
        let is_root = SignedClaim::root(peers[1].signer(), &root(1));
        for p in &mut peers {
            assert_eq!(p.store.adopt_claim(&is_root, &p.id).unwrap(), NEW);
            p.learn(&cert);
        }
        peers[2].store.set_own_person(&beto);
        let autor = By::new(&beto, second, peers[2].pq.public()).unwrap().author();
        let store = &peers[0].store;
        assert!(store.speaks_for(&second, &beto).unwrap());
        assert!(!store.speaks_for(&second, &ana).unwrap());
        assert_eq!(store.devices_of(&beto).unwrap(), [DeviceId(beto), second]);
        assert_eq!(store.devices_of(&ana).unwrap(), [DeviceId(ana)]);

        let nonce = [8u8; 16];
        let log = server_log_id(&ana, &nonce);
        for p in &mut peers[1..] {
            p.store
                .add_pending_join(&log, &[0u8; 16], &ana, true, &[])
                .unwrap();
        }
        let channel = [1u8; 16];
        let create = Payload::ServerCreate {
            name: "Amikos".into(),
            nonce,
        };
        share(0, &mut peers, log, create, 10);
        share(0, &mut peers, log, Payload::MemberAdd { member: beto }, 11);
        let create = Payload::ChannelCreate {
            channel,
            name: "general".into(),
        };
        share(0, &mut peers, log, create, 12);
        let say = |text: &str| Payload::Message {
            channel,
            text: text.into(),
        };
        // Escribe desde los dos, cada uno con su propia numeración.
        let (first, _) = share(1, &mut peers, log, say("desde el primero"), 20);
        let (other, effective) = share(2, &mut peers, log, say("desde el segundo"), 21);
        assert!(effective);
        // Lo suyo lo edita y lo borra desde cualquiera de ellos.
        let edit = Payload::Edit {
            target: first,
            text: "corregido".into(),
        };
        assert!(share(2, &mut peers, log, edit, 22).1);
        assert!(share(1, &mut peers, log, Payload::Delete { target: other }, 23).1);
        // Lo que es solo de la dueña sigue sin poder hacerlo.
        let rename = Payload::ServerRename { name: "Mío".into() };
        assert!(!share(1, &mut peers, log, rename, 24).1);
        for p in &peers {
            let view = p.store.message_view(&log, &first, &p.id).unwrap().unwrap();
            assert_eq!((view.author, view.text.as_str()), (hex(&beto), "corregido"));
            assert!(p.store.message_view(&log, &other, &p.id).unwrap().is_none());
            // En la lista está una vez, y su segundo equipo no es nadie.
            assert_eq!(p.store.members(&log, &p.id, 30, |_| true).unwrap().len(), 2);
            assert!(!p.store.is_member(&log, &second.0).unwrap());
            assert_eq!(p.store.author_seq(&log, &AuthorId(beto)).unwrap(), 3);
            assert_eq!(p.store.author_seq(&log, &autor).unwrap(), 2);
            assert_eq!(p.store.clock(&log).unwrap().clock.len(), 3);
        }
        // Silenciar a la persona alcanza a los dos.
        let mute = Payload::MemberMute {
            member: beto,
            until: 1000,
        };
        share(0, &mut peers, log, mute, 25);
        assert!(!share(1, &mut peers, log, say("no sale"), 26).1);
        assert!(!share(2, &mut peers, log, say("tampoco"), 27).1);

        // Se llama a todos sus equipos, cada uno en su dirección.
        let store = &mut peers[0].store;
        store.set_addr(&DeviceId(beto), b"uno", true).unwrap();
        store.set_addr(&second, b"dos", true).unwrap();
        store.set_addr(&second, b"otra", false).unwrap();
        assert_eq!(store.addr(&DeviceId(beto)).unwrap().unwrap(), b"uno");
        assert_eq!(store.addr(&second).unwrap().unwrap(), b"dos");
        assert_eq!(store.known_peers(&ana).unwrap(), [(beto, DeviceId(beto)), (beto, second)]);

        // Un equipo del que no consta de quién es no habla por nadie.
        let mut stranger = peer();
        stranger.store.ensure_dm(&stranger.id, &ana, 1).unwrap();
        let body = EventBody {
            log,
            author: AuthorId(stranger.id),
            seq: 1,
            ts: 40,
            payload: Payload::MemberLeave,
        };
        let event = Event::create(&stranger.sk, &stranger.pq, None, body);
        let a = &mut peers[0];
        assert!(matches!(
            a.store.ingest(&event, &ana, 40).unwrap(),
            Ingest::NotReady
        ));
    }

    #[test]
    fn equipo_y_persona_ocupan_lo_mismo_en_la_red() {
        // Lo que se envía y se guarda no cambia: un `DeviceId` son sus 32
        // bytes, sin nada delante.
        let id = [7u8; 32];
        assert_eq!(
            postcard::to_stdvec(&DeviceId(id)).unwrap(),
            postcard::to_stdvec(&id).unwrap()
        );
        assert_eq!(
            postcard::to_stdvec(&Payload::ServerHost {
                host: Some(DeviceId(id))
            })
            .unwrap()[1..],
            postcard::to_stdvec(&Some(id)).unwrap()[..]
        );
    }

    fn root(n: u8) -> Root {
        Root::from_seed(&[n; 64])
    }

    impl Peer {
        fn signer(&self) -> Signer<'_> {
            Signer { sk: &self.sk, pq: &self.pq }
        }
        /// Conoce la clave de `other`, como tras recibir su perfil.
        fn meet(&self, other: &Peer) {
            ensure_peer(&self.store.db, &other.id).unwrap();
            self.store
                .db
                .execute(
                    "UPDATE peers SET pq_key = ?2 WHERE id = ?1",
                    params![other.id, other.pq.public()],
                )
                .unwrap();
        }
        fn learn(&mut self, claim: &SignedClaim) -> Learned {
            let me = self.id;
            match claim.claim() {
                Some(Claim::Root { person, .. }) if person == me => {
                    self.store.adopt_claim(claim, &me).unwrap()
                }
                _ => self.store.learn_claim(claim, &me, &[0; 32]).unwrap(),
            }
        }
    }

    const NEW: Learned = Learned::New { gone: None, author: None };

    /// Un corte cuya huella no importa en la prueba.
    fn corte(log: Id32, seq: u64) -> ClaimCut {
        ClaimCut { log, seq, digest: [0; 32] }
    }

    #[test]
    fn cuenta_con_dos_equipos_y_una_baja() {
        let (mut ana, beto, second) = (peer(), peer(), peer());
        let root = root(1);
        let device = DeviceId(second.id);
        let is_root = SignedClaim::root(beto.signer(), &root);
        let is_device = SignedClaim::device(&beto.id, root.signer(), second.signer(), 5);
        let baja = SignedClaim::revoke(&beto.id, root.signer(), device, None, 9);

        // Cada cosa espera a la anterior y, si se repite, no pasa nada.
        assert_eq!(ana.learn(&is_device), Learned::Waiting);
        assert_eq!(ana.learn(&baja), Learned::Waiting);
        // De quien no conozco su perfil, la principal trae su clave.
        assert_eq!(ana.learn(&is_root), NEW);
        assert_eq!(ana.store.pq_key(&beto.id).unwrap().as_deref(), Some(beto.pq.public()));
        assert_eq!(ana.learn(&is_root), Learned::Known);
        assert_eq!(ana.store.root_pin(&beto.id).unwrap(), Some(root.pin()));
        let author = By::new(&beto.id, device, second.pq.public()).map(|by| by.author());
        assert_eq!(ana.learn(&is_device), Learned::New { gone: None, author });
        assert_eq!(ana.learn(&is_device), Learned::Known);
        assert!(ana.store.speaks_for(&device, &beto.id).unwrap());
        assert_eq!(ana.store.devices_of(&beto.id).unwrap(), [DeviceId(beto.id), device]);

        assert_eq!(ana.learn(&baja), Learned::New { gone: Some(device), author: None });
        assert!(ana.store.is_revoked(&beto.id, &device).unwrap());
        assert_eq!(ana.store.devices_of(&beto.id).unwrap(), [DeviceId(beto.id)]);
        // Un alta posterior no la deshace.
        let again = SignedClaim::device(&beto.id, root.signer(), second.signer(), 99);
        assert_eq!(ana.learn(&again), Learned::Known);
        assert!(ana.store.is_revoked(&beto.id, &device).unwrap());

        // Y la baja gana también si llega antes que el alta.
        let mut dani = peer();
        dani.meet(&beto);
        for claim in [&is_root, &baja, &is_device] {
            assert!(matches!(dani.learn(claim), Learned::New { .. }));
        }
        assert!(dani.store.is_revoked(&beto.id, &device).unwrap());
        assert_eq!(dani.store.devices_of(&beto.id).unwrap(), [DeviceId(beto.id)]);
        assert_eq!(dani.store.claims_for(&beto.id, &dani.id).unwrap(), [is_root, is_device, baja]);
    }

    #[test]
    fn declaraciones_falsas_cruzadas_y_contradictorias() {
        let (mut ana, beto, carla, malo, equipo) = (peer(), peer(), peer(), peer(), peer());
        for p in [&beto, &carla, &malo] {
            ana.meet(p);
        }
        let (rb, rc, rm) = (root(1), root(2), root(3));
        let with = |claim: &SignedClaim, f: &dyn Fn(&mut SignedClaim)| {
            let mut c = claim.clone();
            f(&mut c);
            c
        };
        let rechaza = |ana: &mut Peer, claim: &SignedClaim| {
            assert_eq!(ana.learn(claim), Learned::Rejected);
        };

        // Principal: hacen falta las cuatro firmas y la clave conocida.
        let good = SignedClaim::root(beto.signer(), &rb);
        let body = good.claim().unwrap();
        rechaza(&mut ana, &with(&good, &|c| { c.sigs.pop(); }));
        rechaza(&mut ana, &with(&good, &|c| c.sigs.push(c.sigs[0].clone())));
        rechaza(&mut ana, &with(&good, &|c| c.sigs.swap(0, 1)));
        rechaza(&mut ana, &with(&good, &|c| c.sigs[0].sig[0] ^= 1));
        rechaza(&mut ana, &with(&good, &|c| c.sigs[1].pq_sig[0] ^= 1));
        rechaza(&mut ana, &with(&good, &|c| c.body.push(0)));
        rechaza(&mut ana, &SignedClaim::create(&body, &[malo.signer(), rb.signer()]));
        rechaza(&mut ana, &SignedClaim::create(&body, &[beto.signer(), rm.signer()]));
        // Con la clave Ed25519 robada pero otra post-cuántica, tampoco.
        let half = Signer { sk: &beto.sk, pq: &malo.pq };
        rechaza(&mut ana, &SignedClaim::root(half, &rm));
        assert_eq!(ana.store.root_pin(&beto.id).unwrap(), None);

        assert_eq!(ana.learn(&good), NEW);
        assert!(!ana.store.root_conflict(&beto.id).unwrap());
        // Otra bien firmada no la sustituye, pero consta.
        let other = SignedClaim::root(beto.signer(), &rm);
        assert_eq!(ana.learn(&other), Learned::Conflict);
        assert!(ana.store.root_conflict(&beto.id).unwrap());
        assert_eq!(ana.store.root_pin(&beto.id).unwrap(), Some(rb.pin()));

        // La huella del código manda sobre la que llegue primero.
        assert!(ana.store.set_root_pin(&carla.id, &rc.pin()).unwrap());
        assert!(!ana.store.set_root_pin(&carla.id, &rm.pin()).unwrap());
        assert_eq!(ana.learn(&SignedClaim::root(carla.signer(), &rm)), Learned::Conflict);
        assert_eq!(ana.learn(&SignedClaim::root(carla.signer(), &rc)), NEW);
        assert_eq!(ana.learn(&SignedClaim::root(malo.signer(), &rm)), NEW);

        // Equipo: lo firman la principal de esa persona y el propio equipo.
        let d = DeviceId(equipo.id);
        // La de una principal suya que no es la que vale se guarda sin usarla.
        assert!(matches!(ana.learn(&SignedClaim::device(&beto.id, rm.signer(), equipo.signer(), 1)), Learned::New { .. }));
        assert!(!ana.store.speaks_for(&d, &beto.id).unwrap());
        let mine = SignedClaim::device(&malo.id, rm.signer(), equipo.signer(), 1);
        let Some(Claim::Device { device_pq, .. }) = mine.claim() else { panic!() };
        let robo = Claim::Device { person: malo.id, root: *rm.signer().sk.public().as_bytes(), device: d, device_pq, ts: 1 };
        rechaza(&mut ana, &SignedClaim::create(&robo, &[rm.signer(), malo.signer()]));
        rechaza(&mut ana, &SignedClaim::create(&robo, &[rm.signer()]));
        // Ni la propia persona ni la principal son un equipo más.
        rechaza(&mut ana, &SignedClaim::device(&beto.id, rb.signer(), beto.signer(), 1));
        rechaza(&mut ana, &SignedClaim::device(&beto.id, rb.signer(), rb.signer(), 1));
        // Que otro lo tenga también por suyo no se lo quita a nadie.
        let is = SignedClaim::device(&beto.id, rb.signer(), equipo.signer(), 1);
        assert!(matches!(ana.learn(&is), Learned::New { .. }));
        assert!(matches!(ana.learn(&mine), Learned::New { .. }));
        assert!(ana.store.speaks_for(&d, &beto.id).unwrap());
        assert!(ana.store.speaks_for(&d, &malo.id).unwrap());

        // Baja: solo la de su principal; la de otra persona no le afecta.
        assert_eq!(ana.learn(&SignedClaim::revoke(&beto.id, rm.signer(), d, None, 2)), NEW);
        assert_eq!(ana.learn(&SignedClaim::revoke(&beto.id, beto.signer(), d, None, 2)), Learned::Waiting);
        let root_id = *rb.signer().sk.public().as_bytes();
        let ajena = Claim::Revoke { person: beto.id, root: root_id, device: d, cut: None, ts: 2 };
        rechaza(&mut ana, &SignedClaim::create(&ajena, &[equipo.signer()]));
        let baja = SignedClaim::revoke(&malo.id, rm.signer(), d, None, 2);
        assert_eq!(ana.learn(&baja), Learned::New { gone: Some(d), author: None });
        assert!(ana.store.is_revoked(&malo.id, &d).unwrap());
        assert!(ana.store.speaks_for(&d, &beto.id).unwrap());
    }

    #[test]
    fn lo_escrito_tras_la_baja_no_entra() {
        let mut peers = [peer(), peer()];
        let (ana, beto) = (peers[0].id, peers[1].id);
        let rb = root(1);
        let (a, b) = peers.split_at_mut(1);
        a[0].meet(&b[0]);
        let log = dm_log_id(&ana, &beto);
        let me = a[0].id;
        let (a, b) = (&mut a[0], &mut b[0]);
        a.store.ensure_dm(&ana, &beto, 1).unwrap();
        b.store.ensure_dm(&beto, &ana, 1).unwrap();
        let mut say = |text: &str, ts| {
            let (event, _) = b.store.append(&b.sk, &b.pq, log, message(text), ts).unwrap();
            Event::verify(event.raw.clone()).unwrap()
        };
        let evs = [say("uno", 10), say("dos", 11), say("tres", 12)];
        assert!(matches!(a.store.ingest(&evs[0], &me, 20).unwrap(), Ingest::Applied(_)));

        assert_eq!(a.learn(&SignedClaim::root(Signer { sk: &b.sk, pq: &b.pq }, &rb)), NEW);
        let first = DeviceId(beto);
        // De baja y sin saber hasta dónde: se espera.
        let baja = |cut| SignedClaim::revoke(&beto, rb.signer(), first, cut, 30);
        assert!(matches!(a.learn(&baja(None)), Learned::New { gone: Some(_), .. }));
        assert!(matches!(a.store.ingest(&evs[1], &me, 20).unwrap(), Ingest::NotReady));
        assert!(a.store.devices_of(&beto).unwrap().is_empty());
        // Vale hasta el segundo; el tercero no, aunque diga ser de antes. Si
        // hay dos cortes, el más estricto.
        let ids = [evs[0].id, evs[1].id, evs[2].id];
        let hasta = |n: usize| Some(ClaimCut { log, seq: n as u64, digest: run_digest(&ids[..n]) });
        assert_eq!(a.learn(&baja(hasta(2))), NEW);
        assert_eq!(a.learn(&baja(hasta(3))), Learned::Known);
        assert!(matches!(a.store.ingest(&evs[2], &me, 20).unwrap(), Ingest::Rejected));
        // El segundo espera a que cuadre la huella, y uno falso no cuadra.
        assert!(matches!(a.store.ingest(&evs[1], &me, 20).unwrap(), Ingest::Held { last: 2 }));
        assert!(!a.store.vouch(&evs[1], &[[6; 32]]).unwrap());
        assert!(!a.store.vouch(&evs[1], &[ids[1], ids[2]]).unwrap());
        assert!(matches!(a.store.ingest(&evs[1], &me, 20).unwrap(), Ingest::Held { .. }));
        assert!(a.store.vouch(&evs[1], &[ids[1]]).unwrap());
        assert!(matches!(a.store.ingest(&evs[1], &me, 20).unwrap(), Ingest::Applied(_)));
        assert_eq!(a.store.cut_here(&log, &AuthorId(beto)).unwrap(), hasta(2).unwrap());

        // El corte de un registro no se le enseña a quien no está en él.
        let ajeno = [77u8; 32];
        assert_eq!(a.learn(&baja(Some(corte(ajeno, 1)))), Learned::Rejected, "ni lo tengo yo");
        let ajeno = a.store.ensure_dm(&ana, &[78; 32], 1).unwrap();
        assert_eq!(a.learn(&baja(Some(corte(ajeno, 1)))), NEW);
        let told = a.store.claims_for(&beto, &me).unwrap();
        // La principal, la baja y el corte que vale.
        assert_eq!(told.len(), 3);
        assert!(!told.iter().any(|c| contains(&c.body, &ajeno)));
        assert!(a.store.claims_for(&[5; 32], &me).unwrap().is_empty());
    }

    fn forge(p: &Peer, log: Id32, seq: u64, text: &str) -> Event {
        let body = crate::event::EventBody {
            log,
            author: AuthorId(p.id),
            seq,
            ts: 10,
            payload: message(text),
        };
        let body = postcard::to_stdvec(&body).unwrap();
        Event::verify(Event::sign_raw(&p.sk, &p.pq, None, body)).unwrap()
    }

    #[test]
    fn tras_la_baja_no_se_reescribe_lo_anterior() {
        let (mut a, b) = (peer(), peer());
        let rb = root(1);
        a.meet(&b);
        let log = dm_log_id(&a.id, &b.id);
        let me = a.id;
        a.store.ensure_dm(&me, &b.id, 1).unwrap();
        a.learn(&SignedClaim::root(b.signer(), &rb));
        a.learn(&SignedClaim::revoke(&b.id, rb.signer(), DeviceId(b.id), Some(corte(log, 1)), 30));
        let fake = forge(&b, log, 1, "falso");
        assert!(!matches!(a.store.ingest(&fake, &me, 40).unwrap(), Ingest::Applied(_)));
    }

    #[test]
    fn un_equipo_de_baja_no_cambia_el_perfil() {
        let (mut a, b) = (peer(), peer());
        let rb = root(1);
        let profile = |name: &str, ts| {
            SignedProfile::create(&b.sk, &b.pq, name.into(), None, 0, String::new(), ts)
        };
        assert!(a.store.upsert_profile(&profile("Beto", 5)).unwrap().0);
        a.learn(&SignedClaim::root(b.signer(), &rb));
        a.learn(&SignedClaim::revoke(&b.id, rb.signer(), DeviceId(b.id), None, 30));
        assert!(!a.store.upsert_profile(&profile("Impostor", 99)).unwrap().0);
    }

    #[test]
    fn las_invitaciones_de_un_equipo_de_baja_no_valen() {
        let (mut a, b) = (peer(), peer());
        let rb = root(1);
        a.meet(&b);
        let log = [4u8; 32];
        let token = [9u8; 16];
        a.store.set_member_invites(&log, &b.id, &DeviceId(b.id), &[(token, None, None)], 1).unwrap();
        assert!(a.store.invite_ok(&log, &token, 2).unwrap());
        a.learn(&SignedClaim::root(b.signer(), &rb));
        a.learn(&SignedClaim::revoke(&b.id, rb.signer(), DeviceId(b.id), None, 30));
        assert!(!a.store.invite_ok(&log, &token, 40).unwrap());
    }

    /// Al quitar un equipo se anulan todas las de esa persona, también las
    /// hechas desde los demás. Las que haga después valen.
    #[test]
    fn una_baja_anula_todas_las_invitaciones_de_la_persona() {
        let (mut a, b, carla, second) = (peer(), peer(), peer(), peer());
        let rb = root(1);
        a.meet(&b);
        let log = [4u8; 32];
        let device = DeviceId(second.id);
        let invites = |n: u8| [([n; 16], None, None)];
        a.store.set_member_invites(&log, &b.id, &DeviceId(b.id), &invites(1), 1).unwrap();
        a.store.set_member_invites(&log, &b.id, &device, &invites(2), 1).unwrap();
        a.store.set_member_invites(&log, &carla.id, &DeviceId(carla.id), &invites(3), 1).unwrap();
        a.store.create_invite(&log, &[4; 16], 1, None, None).unwrap();
        a.learn(&SignedClaim::root(b.signer(), &rb));
        a.learn(&SignedClaim::device(&b.id, rb.signer(), second.signer(), 5));
        let ok = |a: &Peer, n: u8| a.store.invite_ok(&log, &[n; 16], 40).unwrap();
        assert!((1..=4).all(|n| ok(&a, n)));
        let baja = SignedClaim::revoke(&b.id, rb.signer(), device, None, 30);
        a.learn(&baja);
        assert!(!ok(&a, 1) && !ok(&a, 2));
        // Las de otras personas no cambian.
        assert!(ok(&a, 3) && ok(&a, 4));
        a.store.set_member_invites(&log, &b.id, &DeviceId(b.id), &invites(5), 41).unwrap();
        a.learn(&baja);
        a.learn(&SignedClaim::revoke(&b.id, rb.signer(), device, Some(corte(log, 1)), 30));
        assert!(ok(&a, 5), "las nuevas valen aunque la baja vuelva a llegar");

        // En los equipos de Beto pasa igual con las que hizo él.
        let mut b = b;
        let me = b.id;
        ensure_peer(&b.store.db, &me).unwrap();
        b.store
            .db
            .execute("UPDATE peers SET pq_key = ?2 WHERE id = ?1", params![me, b.pq.public()])
            .unwrap();
        b.store.create_invite(&log, &[6; 16], 1, None, None).unwrap();
        let is_root = SignedClaim::root(b.signer(), &rb);
        b.learn(&is_root);
        b.learn(&baja);
        assert!(!b.store.invite_ok(&log, &[6; 16], 40).unwrap());
    }

    #[test]
    fn mis_otros_equipos_reciben_todos_los_cortes() {
        let (mut a, b, old) = (peer(), peer(), peer());
        let ra = root(2);
        a.meet(&b);
        let me = a.id;
        ensure_peer(&a.store.db, &me).unwrap();
        a.store
            .db
            .execute("UPDATE peers SET pq_key = ?2 WHERE id = ?1", params![me, a.pq.public()])
            .unwrap();
        let log = a.store.ensure_dm(&me, &b.id, 1).unwrap();
        let is_root = SignedClaim::root(a.signer(), &ra);
        a.learn(&is_root);
        let baja = SignedClaim::revoke(&me, ra.signer(), DeviceId(old.id), Some(corte(log, 1)), 30);
        a.learn(&baja);
        assert!(a.store.claims_for(&me, &me).unwrap().contains(&baja));
    }

    #[test]
    fn el_tope_no_frena_una_baja() {
        let (mut a, b) = (peer(), peer());
        let rb = root(1);
        a.meet(&b);
        a.learn(&SignedClaim::root(b.signer(), &rb));
        for n in 0..MAX_CLAIMS as u64 {
            a.store
                .db
                .execute(
                    "INSERT INTO claims(id, person, root, kind, data) VALUES(?1, ?2, X'00', 2, X'00')",
                    params![crate::event::blob_hash(&n.to_le_bytes()), b.id],
                )
                .unwrap();
        }
        let first = DeviceId(b.id);
        a.learn(&SignedClaim::revoke(&b.id, rb.signer(), first, None, 30));
        assert!(a.store.is_revoked(&b.id, &first).unwrap());
    }

    // ── Revisión de seguridad ──

    /// Nadie llena el disco con cuentas inventadas.
    #[test]
    fn lo_de_desconocidos_tiene_tope() {
        let (mut a, b, beto) = (peer(), peer(), peer());
        let me = a.id;
        a.meet(&beto);
        a.store.ensure_dm(&me, &beto.id, 1).unwrap();
        a.learn(&SignedClaim::root(beto.signer(), &root(1)));
        let from = b.id;
        assert!(cabe(&mut a, &b.id, &from, &[]));
        assert!(cabe(&mut a, &beto.id, &from, &[]));
        assert!(!cabe(&mut a, &[7; 32], &from, &[]), "lo de un tercero, no");
        for n in 0..STRANGER_CLAIMS as u64 {
            a.store
                .db
                .execute(
                    "INSERT INTO claims(id, person, root, kind, data) VALUES(?1, ?2, X'00', 0, X'00')",
                    params![crate::event::blob_hash(&n.to_le_bytes()), [(n % 5) as u8; 32]],
                )
                .unwrap();
        }
        // Lleno: se olvida lo de otros desconocidos, nunca lo de mi gente.
        assert!(cabe(&mut a, &b.id, &from, &[]));
        assert_eq!(a.store.strangers(&me).unwrap().1, 0);
        assert!(a.store.root_pin(&beto.id).unwrap().is_some());
        // Si lo llena uno solo, no entra más suyo.
        a.store
            .db
            .execute_batch(&format!(
                "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < {STRANGER_CLAIMS})
                 INSERT INTO claims(id, person, root, kind, data)
                 SELECT randomblob(32), X'{}', X'00', 2, X'00' FROM c",
                hex(&b.id)
            ))
            .unwrap();
        assert!(!cabe(&mut a, &b.id, &from, &[]));
        // Al entrar en un servidor se admite lo que cuente quien invita.
        a.store.add_pending_join(&[9; 32], &[0; 16], &from, true, &[]).unwrap();
        assert!(cabe(&mut a, &[7; 32], &from, &[]));
    }

    /// Si cabría un certificado de esa persona contado por `from`.
    fn cabe(p: &mut Peer, person: &Id32, from: &Id32, online: &[Id32]) -> bool {
        let claim = Claim::Device { person: *person, root: [98; 32], device: DeviceId([99; 32]), device_pq: vec![], ts: 0 };
        let me = p.id;
        p.store.claims_welcome(&claim, from, &me, &online.iter().copied().collect()).unwrap()
    }

    fn srv(peers: &mut [Peer], others: &[Id32]) -> Id32 {
        let owner = peers[0].id;
        let nonce = [8u8; 16];
        let log = server_log_id(&owner, &nonce);
        for p in &mut peers[1..] {
            p.store.add_pending_join(&log, &[0u8; 16], &owner, true, &[]).unwrap();
        }
        share(0, peers, log, Payload::ServerCreate { name: "Amikos".into(), nonce }, 10);
        share(0, peers, log, Payload::ChannelCreate { channel: [1; 16], name: "general".into() }, 11);
        for (i, m) in others.iter().enumerate() {
            share(0, peers, log, Payload::MemberAdd { member: *m }, 12 + i as u64);
        }
        log
    }

    /// Un miembro cualquiera mete en el servidor la clave pública de un equipo
    /// de Beto antes de que Ana tenga su certificado.
    #[test]
    fn rev_envenenar_un_equipo_no_estorba_a_su_baja() {
        let (beto, portatil) = (peer(), peer());
        let mut peers = [peer(), peer()]; // Ana (dueña), Malo (miembro)
        let ids = [peers[1].id, beto.id];
        let log = srv(&mut peers, &ids);
        let d = DeviceId(portatil.id);
        share(1, &mut peers, log, Payload::MemberAdd { member: d.0 }, 20);
        let ana = &mut peers[0];
        let rb = root(1);
        assert_eq!(ana.learn(&SignedClaim::root(beto.signer(), &rb)), NEW);
        let cert = SignedClaim::device(&beto.id, rb.signer(), portatil.signer(), 5);
        assert!(matches!(ana.learn(&cert), Learned::New { .. }));
        assert!(ana.store.known_peers(&ana.id).unwrap().contains(&(beto.id, d)));
        ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), d, None, 30));
        assert!(ana.store.is_revoked(&beto.id, &d).unwrap());
        assert!(!ana.store.known_peers(&ana.id).unwrap().contains(&(beto.id, d)));
        // Quien se presente con esa clave es el miembro inventado, no Beto.
        assert!(!ana.store.speaks_for(&d, &beto.id).unwrap());
    }

    /// El código que da un segundo equipo nombra a la persona, y sirve antes de
    /// tener su certificado.
    #[test]
    fn rev_codigo_de_un_segundo_equipo() {
        use crate::codes::{Card, FriendCode, Who};
        let (mut ana, beto, portatil) = (peer(), peer(), peer());
        let rb = root(1);
        let d = DeviceId(portatil.id);
        let is_root = SignedClaim::root(beto.signer(), &rb);
        let mut casa = peer();
        assert_eq!(casa.learn(&is_root), NEW);
        let (pin, sig) = casa.store.card(&beto.id).unwrap().unwrap();
        let code = FriendCode(Who {
            person: beto.id,
            pq: crate::event::pq_pin(beto.pq.public()),
            first: None,
            card: Some(Card { root: pin, sig }),
            via: vec![iroh::EndpointAddr::new(portatil.sk.public())],
            gone: None,
        });
        let text = code.encode();
        assert!(text.starts_with("fzu2_"));
        let FriendCode(who) = FriendCode::decode(&text).unwrap();
        assert_eq!(who, code.0);
        lee(&mut ana, &who);
        // Hasta que hable el otro, al primero ni se le llama ni se le admite.
        assert_eq!(ana.store.known_peers(&ana.id).unwrap(), [(beto.id, d)]);
        assert!(!ana.store.speaks_for(&DeviceId(beto.id), &beto.id).unwrap());
        assert_eq!(ana.learn(&is_root), NEW);
        let cert = SignedClaim::device(&beto.id, rb.signer(), portatil.signer(), 5);
        assert!(matches!(ana.learn(&cert), Learned::New { .. }));
        assert!(!ana.store.speaks_for(&DeviceId(beto.id), &beto.id).unwrap());
        assert!(ana.store.first_cleared(&beto.id).unwrap());
        assert!(ana.store.speaks_for(&DeviceId(beto.id), &beto.id).unwrap());
        // A quien ya conocía a Beto, el código no le cambia nada.
        let mut carla = peer();
        let me = carla.id;
        carla.store.ensure_dm(&me, &beto.id, 1).unwrap();
        lee(&mut carla, &who);
        assert!(carla.store.speaks_for(&DeviceId(beto.id), &beto.id).unwrap());
    }

    /// Lo que hace el nodo al leer un código.
    fn lee(p: &mut Peer, who: &crate::codes::Who) -> bool {
        let me = p.id;
        let ok = p.store.set_pq_pin(&who.person, &who.pq).unwrap();
        if who.first.is_none() {
            p.store.beware_first(&who.person, who.gone.as_ref(), &me).unwrap();
        }
        let ok = ok && who.card.as_ref().is_none_or(|c| p.store.set_root_pin(&who.person, &c.root).unwrap());
        let addrs: Vec<_> = who.addrs().map(|a| (DeviceId(*a.id.as_bytes()), vec![1])).collect();
        p.store.set_hints(&who.person, &addrs).unwrap();
        p.store.ensure_dm(&me, &who.person, 1).unwrap();
        ok
    }

    /// Con la clave robada de Beto, Malo lo certifica como equipo suyo y lo da
    /// de baja. Beto no pierde nada, llegue antes lo de uno o lo del otro.
    #[test]
    fn rev_nadie_se_apropia_de_un_equipo_robado() {
        let (beto, malo) = (peer(), peer());
        let (rb, rm) = (root(1), root(3));
        let x = DeviceId(beto.id);
        let suyo = [SignedClaim::root(beto.signer(), &rb)];
        let robo = [
            SignedClaim::root(malo.signer(), &rm),
            SignedClaim::device(&malo.id, rm.signer(), beto.signer(), 1),
            SignedClaim::revoke(&malo.id, rm.signer(), x, None, 30),
        ];
        let nonce = [5u8; 16];
        let log = server_log_id(&beto.id, &nonce);
        for orden in [[&suyo[..], &robo[..]].concat(), [&robo[..], &suyo[..]].concat()] {
            let mut ana = peer();
            for c in &orden {
                assert!(matches!(ana.learn(c), Learned::New { .. }));
            }
            assert!(ana.store.is_revoked(&malo.id, &x).unwrap());
            assert!(ana.store.speaks_for(&x, &beto.id).unwrap());
            assert_eq!(ana.store.devices_of(&beto.id).unwrap(), [x]);
            // Y sus servidores siguen entrando.
            ana.store.add_pending_join(&log, &[0; 16], &beto.id, true, &[]).unwrap();
            let payload = Payload::ServerCreate { name: "S".into(), nonce };
            let body = EventBody { log, author: AuthorId(beto.id), seq: 1, ts: 5, payload };
            let ev = Event::create(&beto.sk, &beto.pq, None, body);
            let me = ana.id;
            assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Applied(_)));
            // La baja de verdad, la de Beto, sí lo corta.
            ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), x, None, 31));
            assert!(!ana.store.speaks_for(&x, &beto.id).unwrap());
        }
    }

    /// Un administrador cesado no puede seguir mandando desde otro equipo.
    #[test]
    fn rev_admin_cesado_con_otro_equipo() {
        let mut peers = [peer(), peer()];
        let malo = peers[1].id;
        let log = srv(&mut peers, &[malo]);
        share(0, &mut peers, log, Payload::MemberRole { member: malo, admin: true, seq: 0 }, 20);
        for n in 0..5 {
            share(1, &mut peers, log, Payload::Message { channel: [1; 16], text: format!("{n}") }, 21);
        }
        share(0, &mut peers, log, Payload::MemberRole { member: malo, admin: false, seq: 5 }, 30);
        let create = |n: u8| Payload::ChannelCreate { channel: [n; 16], name: "colado".into() };
        assert!(!share(1, &mut peers, log, create(40), 31).1, "cesado: su primer equipo ya no puede");
        let otro = peer();
        let rm = root(3);
        let (a, m) = peers.split_at_mut(1);
        let ana = &mut a[0];
        ana.meet(&m[0]);
        assert_eq!(ana.learn(&SignedClaim::root(m[0].signer(), &rm)), NEW);
        assert!(matches!(ana.learn(&SignedClaim::device(&malo, rm.signer(), otro.signer(), 1)), Learned::New { .. }));
        assert!(!ana.store.can_manage(&log, &malo).unwrap());
        let me = ana.id;
        for (seq, payload) in [(1, create(41)), (2, Payload::MemberMute { member: [9; 32], until: 9999 })] {
            let by = By::new(&malo, DeviceId(otro.id), otro.pq.public()).unwrap();
            let body = EventBody { log, author: by.author(), seq, ts: 50, payload };
            let ev = Event::create(&otro.sk, &otro.pq, Some(by), body);
            // Se guarda, pero no vale: ya no es administrador.
            match ana.store.ingest(&ev, &me, 50).unwrap() {
                Ingest::Applied(a) => assert!(!a.effective),
                other => panic!("{other:?}"),
            }
        }
        assert!(!ana.store.has_channel(&log, &[41; 16]).unwrap());
    }

    /// Un servidor quitado de la lista se aloja en un equipo, no en todos los
    /// de su dueña.
    #[test]
    fn lo_quitado_de_la_lista_se_aloja_en_un_solo_equipo() {
        let mut peers = [peer()];
        let log = srv(&mut peers, &[]);
        let ana = peers[0].id;
        let first = DeviceId::first_of(&ana);
        share(0, &mut peers, log, Payload::ServerHost { host: Some(first) }, 20);
        let store = &peers[0].store;
        store.set_server_hidden(&log, true).unwrap();
        let aqui = |device: &DeviceId| {
            let list = store.hidden_servers(&ana, device).unwrap();
            assert!(list.len() == 1 && list[0].is_owner);
            list[0].hosted_here
        };
        assert!(aqui(&first) && !aqui(&DeviceId([5; 32])));
    }

    /// Los borradores con varios equipos. Al quedar fuera de un servidor o
    /// perder su sitio se borran, lo mande quien lo mande; dar de baja otro
    /// equipo mío no los toca.
    #[test]
    fn los_borradores_con_varios_equipos() {
        // Yo soy Beto en `yo`; `ana2` y `mio2` son los segundos equipos.
        let (ra, rb) = (root(1), root(2));
        let canal = |n: u8| DraftPlace { channel: Some([n; 16]), ..Default::default() };
        for caso in 0..5 {
            let mut peers = [peer(), peer()];
            let (ana, beto) = (peers[0].id, peers[1].id);
            let log = srv(&mut peers, &[beto]);
            share(0, &mut peers, log, Payload::ChannelCreate { channel: [2; 16], name: "otro".into() }, 20);
            let (ana2, mio2) = (peer(), peer());
            let claims = [
                SignedClaim::root(peers[0].signer(), &ra),
                SignedClaim::device(&ana, ra.signer(), ana2.signer(), 1),
                SignedClaim::root(peers[1].signer(), &rb),
                SignedClaim::device(&beto, rb.signer(), mio2.signer(), 1),
            ];
            let yo = &mut peers[1];
            for claim in &claims {
                assert!(matches!(yo.store.adopt_claim(claim, &beto).unwrap(), Learned::New { .. }));
            }
            let dm = yo.store.ensure_dm(&beto, &ana, 1).unwrap();
            for place in [
                DraftPlace { log: Some(log), ..canal(1) },
                DraftPlace { log: Some(log), ..canal(2) },
                DraftPlace { log: Some(dm), ..Default::default() },
                DraftPlace { kind: Some("profile"), ..Default::default() },
            ] {
                yo.store.set_draft(&place, "a medias", 1, None).unwrap();
            }
            assert_eq!(yo.store.drafts().unwrap().len(), 4);
            let (quien, de, payload, quedan) = match caso {
                0 => (&ana, &ana2, Payload::MemberRemove { member: beto }, 2),
                // Sin palabras solo vale desde el equipo que lo creó.
                1 => (&ana, &ana2, Payload::ServerDelete, 4),
                2 => (&ana, &ana2, Payload::ChannelDelete { channel: [2; 16] }, 3),
                3 => (&beto, &mio2, Payload::MemberLeave, 2),
                _ => {
                    let baja = SignedClaim::revoke(&beto, rb.signer(), DeviceId(mio2.id), Some(corte(log, 1)), 30);
                    yo.learn(&baja);
                    assert!(yo.store.is_revoked(&beto, &DeviceId(mio2.id)).unwrap());
                    assert_eq!(yo.store.drafts().unwrap().len(), 4, "los míos siguen");
                    continue;
                }
            };
            let by = By::new(quien, DeviceId(de.id), de.pq.public()).unwrap();
            let body = EventBody { log, author: by.author(), seq: 1, ts: 40, payload };
            let ev = Event::create(&de.sk, &de.pq, Some(by), body);
            assert!(matches!(yo.store.ingest(&ev, &beto, 40).unwrap(), Ingest::Applied(_)), "caso {caso}");
            assert_eq!(yo.store.drafts().unwrap().len(), quedan, "caso {caso}");
            // Y un guardado que llegue tarde no lo resucita.
            yo.store.set_draft(&DraftPlace { log: Some(log), ..canal(2) }, "tarde", 1, None).unwrap();
            assert_eq!(yo.store.drafts().unwrap().len(), quedan, "caso {caso}");
        }
    }

    /// Que `device` aloja `log`, dicho por él en nombre de `owner`.
    fn aloja(owner: &Id32, device: &Peer, log: Id32) -> Event {
        let by = By::new(owner, DeviceId(device.id), device.pq.public()).unwrap();
        let payload = Payload::ServerHost { host: Some(DeviceId(device.id)) };
        let body = EventBody { log, author: by.author(), seq: 1, ts: 5, payload };
        Event::create(&device.sk, &device.pq, Some(by), body)
    }

    /// Quitar un equipo que alojaba anula las invitaciones de los demás, en
    /// ese servidor y en ningún otro. Da igual qué llegue antes: la baja, o
    /// que alojaba.
    #[test]
    fn la_baja_de_quien_alojaba_anula_las_de_los_demas() {
        for baja_antes in [false, true] {
            let mut peers = [peer(), peer()];
            let (dueno, miembro) = (peers[0].id, peers[1].id);
            let log = srv(&mut peers, &[miembro]);
            let (robado, carla) = (peer(), peer());
            let device = DeviceId(robado.id);
            let ra = root(1);
            let is_root = SignedClaim::root(peers[0].signer(), &ra);
            let cert = SignedClaim::device(&dueno, ra.signer(), robado.signer(), 1);
            let baja = SignedClaim::revoke(&dueno, ra.signer(), device, None, 30);
            let host = aloja(&dueno, &robado, log);
            for p in &mut peers {
                let me = p.id;
                p.learn(&is_root);
                p.learn(&cert);
                // Otro servidor del mismo dueño, que ese equipo no alojó.
                p.store
                    .db
                    .execute(
                        "INSERT INTO logs(id, kind, name, owner, created) VALUES(?1, 1, 'x', ?2, 1)",
                        params![[7u8; 32], dueno],
                    )
                    .unwrap();
                for (n, l) in [(1, log), (2, [7; 32])] {
                    p.store.create_invite(&l, &[n; 16], 1, None, None).unwrap();
                    let suya = [([n + 10; 16], None, None)];
                    p.store.set_member_invites(&l, &carla.id, &DeviceId(carla.id), &suya, 1).unwrap();
                }
                if baja_antes {
                    p.learn(&baja);
                    assert!(p.store.ingest(&host, &me, 40).is_ok());
                    assert_eq!(p.store.host_of(&log).unwrap(), None);
                } else {
                    assert!(matches!(p.store.ingest(&host, &me, 40).unwrap(), Ingest::Applied(_)));
                    assert_eq!(p.store.host_of(&log).unwrap(), Some(device));
                    p.learn(&baja);
                }
            }
            let ok = |p: &Peer, l: &Id32, n: u8| p.store.invite_ok(l, &[n; 16], 50).unwrap();
            for p in &peers {
                assert!(!ok(p, &log, 11), "la de Carla, en el que alojaba");
                assert!(ok(p, &[7; 32], 12), "en el otro no cambia");
            }
            let m = &mut peers[1];
            assert!(ok(m, &[7; 32], 2));
            // Si ya sabía la baja, nunca se la dio: no hay nada que anular.
            assert_eq!(ok(m, &log, 1), baja_antes);
            let mine = m.store.invites(&log, 50).unwrap();
            assert_eq!((mine.len(), mine[0].voided), (1, !baja_antes), "sigue en su lista");
            assert_eq!(m.store.invites_to_share(&log, 50).unwrap().len(), usize::from(baja_antes));
            // Las que haga después valen, aunque todo vuelva a llegar.
            m.store.create_invite(&log, &[3; 16], 51, None, None).unwrap();
            m.store.set_member_invites(&log, &carla.id, &DeviceId(carla.id), &[([13; 16], None, None)], 51).unwrap();
            m.learn(&baja);
            m.learn(&SignedClaim::revoke(&dueno, ra.signer(), device, Some(corte(log, 1)), 30));
            let _ = m.store.ingest(&host, &miembro, 52);
            assert!(ok(m, &log, 3) && ok(m, &log, 13));
            // Y la anulada se puede quitar de la lista.
            assert!(m.store.delete_invite(&log, &[1; 16]).unwrap());
        }
    }

    /// Nadie anula las invitaciones de un servidor ajeno: ni diciendo que lo
    /// aloja, ni certificando y dando de baja el equipo que sí lo aloja.
    #[test]
    fn nadie_anula_las_invitaciones_de_un_servidor_ajeno() {
        let mut peers = [peer(), peer()];
        let (dueno, miembro) = (peers[0].id, peers[1].id);
        let log = srv(&mut peers, &[miembro]);
        let (malo, suyo, bueno) = (peer(), peer(), peer());
        let (ra, rm) = (root(1), root(3));
        let m = &mut peers[1];
        m.meet(&malo);
        m.learn(&SignedClaim::root(malo.signer(), &rm));
        m.learn(&SignedClaim::device(&malo.id, rm.signer(), suyo.signer(), 1));
        m.store.create_invite(&log, &[1; 16], 1, None, None).unwrap();
        m.store.set_member_invites(&log, &dueno, &DeviceId(dueno), &[([2; 16], None, None)], 1).unwrap();
        let hosted = |p: &Peer| -> i64 {
            p.store.db.query_row("SELECT COUNT(*) FROM hosted", [], |r| r.get(0)).unwrap()
        };
        // Dice que aloja, en su nombre y en el del dueño.
        let _ = m.store.ingest(&aloja(&malo.id, &suyo, log), &miembro, 5);
        let _ = m.store.ingest(&aloja(&dueno, &suyo, log), &miembro, 5);
        assert_eq!(hosted(m), 0);
        m.learn(&SignedClaim::revoke(&malo.id, rm.signer(), DeviceId(suyo.id), None, 9));

        // El del dueño aloja de verdad, y el malo tiene su clave.
        let is_root = SignedClaim::root(peers[0].signer(), &ra);
        let m = &mut peers[1];
        m.learn(&is_root);
        m.learn(&SignedClaim::device(&dueno, ra.signer(), bueno.signer(), 1));
        assert!(matches!(m.store.ingest(&aloja(&dueno, &bueno, log), &miembro, 6).unwrap(), Ingest::Applied(_)));
        assert_eq!(hosted(m), 1);
        m.learn(&SignedClaim::device(&malo.id, rm.signer(), bueno.signer(), 1));
        m.learn(&SignedClaim::revoke(&malo.id, rm.signer(), DeviceId(bueno.id), None, 9));
        assert!(m.store.is_revoked(&malo.id, &DeviceId(bueno.id)).unwrap());
        assert!([1, 2].iter().all(|n| m.store.invite_ok(&log, &[*n; 16], 50).unwrap()));
        assert!(!m.store.invites(&log, 50).unwrap()[0].voided);
    }

    /// Un perfil de antes sabe quién aloja cada servidor, y sus invitaciones
    /// siguen valiendo.
    #[test]
    fn un_perfil_anterior_recuerda_quien_aloja() {
        let mut a = peer();
        let path = a.dir.path().join("t.db");
        let log = [4u8; 32];
        a.store
            .db
            .execute(
                "INSERT INTO logs(id, kind, name, owner, created, host) VALUES(?1, 1, 'x', ?2, 1, ?2)",
                params![log, [8u8; 32]],
            )
            .unwrap();
        a.store.create_invite(&log, &[1; 16], 1, None, None).unwrap();
        a.store.db.execute_batch("ALTER TABLE invites DROP COLUMN voided; DROP TABLE hosted;").unwrap();
        a.store = Store::open(&path, None).unwrap();
        let n: i64 = a
            .store
            .db
            .query_row("SELECT COUNT(*) FROM hosted WHERE log = device OR device = ?1", params![[8u8; 32]], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        assert!(a.store.invite_ok(&log, &[1; 16], 2).unwrap());
    }

    /// Solo con la huella del código, la baja puede llegar antes que el
    /// perfil: la clave de esa persona se aprende igual.
    #[test]
    fn rev_baja_antes_que_el_perfil() {
        let (mut ana, beto) = (peer(), peer());
        let rb = root(1);
        assert!(ana.store.set_pq_pin(&beto.id, &crate::event::pq_pin(beto.pq.public())).unwrap());
        assert_eq!(ana.learn(&SignedClaim::root(beto.signer(), &rb)), NEW);
        ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), DeviceId(beto.id), None, 30));
        let old = SignedProfile::create(&beto.sk, &beto.pq, "Beto".into(), None, 0, String::new(), 5);
        assert!(!ana.store.upsert_profile(&old).unwrap().0);
        // Pero su clave ya vino comprobada en la declaración de la principal.
        assert_eq!(
            ana.store.pq_key(&beto.id).unwrap().as_deref(),
            Some(beto.pq.public())
        );
    }

    /// Un código con una principal inventada no la fija: no la firmó esa persona.
    #[test]
    fn rev_un_codigo_falso_no_bloquea_las_bajas() {
        use crate::codes::{Card, FriendCode, Who};
        let (mut ana, beto, malo) = (peer(), peer(), peer());
        ana.meet(&beto);
        let rb = root(1);
        let code = FriendCode(Who {
            person: beto.id,
            pq: crate::event::pq_pin(beto.pq.public()),
            first: Some(iroh::EndpointAddr::new(beto.sk.public())),
            card: Some(Card { root: [66; 32], sig: malo.sk.sign(b"otra cosa").to_bytes().to_vec() }),
            via: vec![],
            gone: None,
        });
        let FriendCode(who) = FriendCode::decode(&code.encode()).unwrap();
        assert_eq!(who.card, None);
        assert!(lee(&mut ana, &who));
        assert_eq!(ana.learn(&SignedClaim::root(beto.signer(), &rb)), NEW);
        let first = DeviceId(beto.id);
        ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), first, None, 30));
        assert!(ana.store.is_revoked(&beto.id, &first).unwrap());
    }

    // ── Segunda revisión ──

    fn relleno(a: &Peer, person: &Id32, via: &Id32) {
        a.store
            .db
            .execute_batch(&format!(
                "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < {STRANGER_CLAIMS})
                 INSERT INTO claims(id, person, root, kind, data, via)
                 SELECT randomblob(32), X'{}', X'00', 1, X'00', X'{}' FROM c",
                hex(person),
                hex(via)
            ))
            .unwrap();
    }

    /// Beto conecta y cuenta su baja; aún no han hablado. Dos identidades de
    /// Malo llenan el cupo: lo de quien sigue conectado no se olvida.
    #[test]
    fn rev2_un_desconocido_no_hace_olvidar_una_baja() {
        let (mut ana, beto, malo) = (peer(), peer(), peer());
        let me = ana.id;
        let rb = root(1);
        let robado = DeviceId(beto.id);
        ana.meet(&beto);
        assert!(cabe(&mut ana, &beto.id, &beto.id, &[]));
        ana.learn(&SignedClaim::root(beto.signer(), &rb));
        ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), robado, None, 30));
        assert!(ana.store.is_revoked(&beto.id, &robado).unwrap());
        relleno(&ana, &[66; 32], &[66; 32]);
        assert!(cabe(&mut ana, &malo.id, &malo.id, &[beto.id, malo.id]));
        assert_eq!(ana.store.strangers(&me).unwrap().0, [beto.id]);
        // Ahora ya hablan, en la misma conexión.
        ana.store.ensure_dm(&me, &beto.id, 1).unwrap();
        assert!(ana.store.is_revoked(&beto.id, &robado).unwrap());
        assert!(!ana.store.devices_of(&beto.id).unwrap().contains(&robado), "ni lo llama");
    }

    /// Una invitación pegada que no contesta no impide hacer sitio, y la baja
    /// de un equipo que es suyo entra aunque no lo haya.
    #[test]
    fn rev2_el_cupo_lleno_no_impide_una_baja_legitima() {
        let (mut ana, beto) = (peer(), peer());
        let me = ana.id;
        ana.meet(&beto);
        ana.store.add_pending_join(&[9; 32], &[0; 16], &[77; 32], true, &[]).unwrap();
        relleno(&ana, &[66; 32], &[66; 32]);
        assert!(!cabe(&mut ana, &beto.id, &beto.id, &[[66; 32]]), "todos conectados");
        ana.learn(&SignedClaim::root(beto.signer(), &root(1)));
        let root = *root(1).signer().sk.public().as_bytes();
        let baja = Claim::Revoke { person: beto.id, root, device: DeviceId(beto.id), cut: None, ts: 1 };
        let online = [[66; 32]].into();
        assert!(ana.store.claims_welcome(&baja, &beto.id, &me, &online).unwrap());
        assert!(cabe(&mut ana, &beto.id, &beto.id, &[]));
    }

    /// Un miembro mete a gente inventada en el servidor: deja de contar como
    /// desconocida, pero lo que él cuente sigue teniendo tope.
    #[test]
    fn rev2_el_tope_no_se_salta_con_miembros_inventados() {
        let mut peers = [peer(), peer()];
        let malo = peers[1].id;
        let log = srv(&mut peers, &[malo]);
        for n in 100..110u8 {
            share(1, &mut peers, log, Payload::MemberAdd { member: [n; 32] }, 20 + n as u64);
        }
        let from = malo;
        for n in 100..110u8 {
            let full = (n - 99) as usize * STRANGER_CLAIMS >= SENDER_CLAIMS;
            // De cada uno, aun con el cupo lleno, unas pocas.
            assert!(cabe(&mut peers[0], &[n; 32], &from, &[]));
            relleno(&peers[0], &[n; 32], &malo);
            assert_eq!(cabe(&mut peers[0], &[n; 32], &from, &[]), !full);
        }
        // Y lo que cuenten los demás sigue entrando.
        assert!(cabe(&mut peers[0], &[100; 32], &[101; 32], &[]));
    }

    /// De mis otros equipos acepto lo que cuenten de cualquiera. Lo del
    /// segundo equipo de alguien que aún no conozco necesita presentación.
    #[test]
    fn rev2_los_topes_no_estorban_a_mis_equipos() {
        let (mut ana, carla, nuevo, beto, portatil) = (peer(), peer(), peer(), peer(), peer());
        let me = ana.id;
        let ra = root(1);
        ana.meet(&carla);
        ensure_peer(&ana.store.db, &me).unwrap();
        ana.store.db.execute("UPDATE peers SET pq_key = ?2 WHERE id = ?1", params![me, ana.pq.public()]).unwrap();
        let own = SignedClaim::root(ana.signer(), &ra);
        ana.learn(&own);
        ana.learn(&SignedClaim::device(&me, ra.signer(), nuevo.signer(), 1));
        assert!(ana.store.speaks_for(&DeviceId(nuevo.id), &me).unwrap());
        assert!(cabe(&mut ana, &carla.id, &me, &[]));
        // El segundo equipo de alguien que no conozco se presenta él solo.
        let rb = root(2);
        let is_root = SignedClaim::root(beto.signer(), &rb);
        let cert = SignedClaim::device(&beto.id, rb.signer(), portatil.signer(), 1);
        let d = DeviceId(portatil.id);
        let hola = |ana: &mut Peer, person: &Id32, device: &DeviceId| {
            ana.store.introduce(person, &is_root, &cert, device, &me, &HashSet::new()).unwrap()
        };
        assert!(!hola(&mut ana, &carla.id, &d), "no es de quien dice");
        assert!(!hola(&mut ana, &beto.id, &DeviceId(carla.id)), "no es quien llama");
        assert!(hola(&mut ana, &beto.id, &d));
        assert!(cabe(&mut ana, &beto.id, &beto.id, &[]));
        ana.learn(&SignedClaim::revoke(&beto.id, rb.signer(), d, None, 2));
        assert!(!hola(&mut ana, &beto.id, &d), "de baja");
    }

    /// Sin el freno, el dueño manda también desde su segundo equipo.
    #[test]
    fn el_dueno_manda_desde_su_segundo_equipo() {
        let mut peers = [peer(), peer()];
        let duena = peers[0].id;
        let ids = [peers[1].id];
        let log = srv(&mut peers, &ids);
        let segundo = peer();
        let r = root(1);
        let is_root = SignedClaim::root(peers[0].signer(), &r);
        let (a, b) = peers.split_at_mut(1);
        let ana = &mut b[0];
        ana.meet(&a[0]);
        ana.learn(&is_root);
        ana.learn(&SignedClaim::device(&duena, r.signer(), segundo.signer(), 1));
        let by = By::new(&duena, DeviceId(segundo.id), segundo.pq.public()).unwrap();
        let body = EventBody {
            log,
            author: by.author(),
            seq: 1,
            ts: 50,
            payload: Payload::ChannelCreate { channel: [41; 16], name: "legitimo".into() },
        };
        let ev = Event::create(&segundo.sk, &segundo.pq, Some(by), body);
        let me = ana.id;
        match ana.store.ingest(&ev, &me, 50).unwrap() {
            Ingest::Applied(a) => assert!(a.effective),
            other => panic!("{other:?}"),
        }
        assert_eq!(ana.store.author_seq(&log, &by.author()).unwrap(), 1);
        assert!(ana.store.has_channel(&log, &[41; 16]).unwrap());
    }

    /// Pasado el tope de una persona, la baja entra, y también hasta dónde
    /// vale en cada registro mío: sin eso no se admitiría nada más de ahí.
    #[test]
    fn con_el_tope_lleno_entran_la_baja_y_sus_cortes() {
        let mut peers = [peer(), peer()];
        let beto = peers[1].id;
        let log = srv(&mut peers, &[beto]);
        let r = root(1);
        let is_root = SignedClaim::root(peers[1].signer(), &r);
        let (a, b) = peers.split_at_mut(1);
        let ana = &mut a[0];
        ana.meet(&b[0]);
        ana.learn(&is_root);
        for _ in 0..8 {
            relleno(ana, &beto, &beto);
        }
        let robado = DeviceId(beto);
        let corte = ana.store.cut_here(&log, &AuthorId(beto)).unwrap();
        let ajeno = ClaimCut { log: [3; 32], ..corte.clone() };
        let me = ana.id;
        let mut baja = |cut: Option<ClaimCut>, ts| {
            let claim = SignedClaim::revoke(&beto, r.signer(), robado, cut, ts);
            let body = claim.claim().unwrap();
            ana.store.claims_welcome(&body, &beto, &me, &HashSet::new()).unwrap()
                && matches!(ana.learn(&claim), Learned::New { .. })
        };
        assert!(baja(None, 1));
        assert!(!baja(None, 2), "ya se sabe");
        assert!(baja(Some(corte.clone()), 3));
        assert!(!baja(Some(corte), 4), "ya se sabe");
        assert!(!baja(Some(ajeno), 5), "de un registro que no tengo");
    }

    // ── Formato de varios equipos ──

    fn own(p: &Peer, log: Id32, by: Option<By>, seq: u64, payload: Payload) -> Event {
        let author = by.map_or(AuthorId(p.id), |by| by.author());
        Event::create(&p.sk, &p.pq, by, EventBody { log, author, seq, ts: 10 + seq, payload })
    }

    /// Como `own`, con una lista vacía detrás: de la versión del paso 1, sin
    /// conocer nada de los demás.
    fn own_new(p: &Peer, log: Id32, by: Option<By>, seq: u64, payload: Payload) -> Event {
        let author = by.map_or(AuthorId(p.id), |by| by.author());
        let body = EventBody { log, author, seq, ts: 10 + seq, payload };
        Event::create_with(&p.sk, &p.pq, by, body, Some(&Known::default()))
    }

    /// De quién es un evento va en su firma, y no se puede cambiar.
    #[test]
    fn la_firma_dice_de_quien_es_el_evento() {
        let (beto, carla, segundo) = (peer(), peer(), peer());
        let d = DeviceId(segundo.id);
        let by = |p: &Peer| By::new(&p.id, d, segundo.pq.public()).unwrap();
        assert_ne!(by(&beto).author(), by(&carla).author(), "con cada persona es otro autor");
        assert!(By::new(&beto.id, DeviceId(beto.id), beto.pq.public()).is_none());
        let bueno = own(&segundo, [1; 32], Some(by(&beto)), 1, message("hola"));
        assert_eq!(bueno.raw.sig.len(), 160);
        let leido = Event::verify(bueno.raw.clone()).unwrap();
        assert_eq!((leido.person(), leido.device()), (beto.id, d));
        assert!(leido.pq_ok(segundo.pq.public()) && !leido.pq_ok(beto.pq.public()));
        let falla = |f: &dyn Fn(&mut SignedEvent)| {
            let mut raw = bueno.raw.clone();
            f(&mut raw);
            assert!(Event::verify(raw).is_none());
        };
        falla(&|r| r.sig.truncate(64));
        falla(&|r| r.sig.push(0));
        falla(&|r| r.sig[64..96].copy_from_slice(&carla.id));
        falla(&|r| r.sig[64..96].copy_from_slice(&d.0));
        falla(&|r| r.sig[130] ^= 1);
        falla(&|r| r.sig[0] ^= 1);
        // Ni firmando como siempre con el autor de un segundo equipo, ni al
        // revés.
        let body = postcard::to_stdvec(&bueno.body).unwrap();
        assert!(Event::verify(Event::sign_raw(&segundo.sk, &segundo.pq, None, body)).is_none());
        let body = own(&beto, [1; 32], None, 1, message("hola")).raw.body;
        assert!(Event::verify(Event::sign_raw(&segundo.sk, &segundo.pq, Some(by(&beto)), body)).is_none());
        // Ni diciendo ser el segundo equipo de uno mismo.
        let propio = By { person: d.0, device: d, pin: pq_pin(segundo.pq.public()) };
        let ev = own(&segundo, [1; 32], Some(propio), 1, message("hola"));
        assert!(Event::verify(ev.raw).is_none());
    }

    /// Dos principales bien firmadas: vale la primera, pero al elegir queda
    /// igual en todos, hayan llegado como hayan llegado.
    #[test]
    fn elegir_principal_deja_lo_mismo_en_cualquier_orden() {
        let (beto, viejo, nuevo) = (peer(), peer(), peer());
        let (buena, mala) = (root(1), root(2));
        let id = |r: &Root| *r.signer().sk.public().as_bytes();
        let de = |r: &Root, p: &Peer, baja: &Peer| [
            SignedClaim::root(beto.signer(), r),
            SignedClaim::device(&beto.id, r.signer(), p.signer(), 1),
            SignedClaim::revoke(&beto.id, r.signer(), DeviceId(baja.id), None, 2),
        ];
        let (a, b) = (de(&buena, &nuevo, &beto), de(&mala, &viejo, &nuevo));
        for (orden, gana) in [([&a[..], &b[..]].concat(), &buena), ([&b[..], &a[..]].concat(), &mala)] {
            let mut ana = peer();
            for c in &orden {
                assert!(!matches!(ana.learn(c), Learned::Rejected | Learned::Waiting));
            }
            assert_eq!(ana.store.root_pin(&beto.id).unwrap(), Some(gana.pin()));
            assert!(ana.store.root_conflict(&beto.id).unwrap());
            // A los demás solo les cuento lo de la que vale para mí.
            ana.store.ensure_dm(&ana.id, &beto.id, 1).unwrap();
            let cuenta = ana.store.claims_for(&beto.id, &ana.id).unwrap();
            assert!(cuenta.len() == 3 && cuenta.iter().all(|c| *c.claim().unwrap().root() == id(gana)));
            let me = ana.id;
            let cae = ana.store.choose_root(&beto.id, &id(&buena), &me).unwrap();
            assert_eq!(cae.is_empty(), gana.pin() == buena.pin());
            assert_eq!(ana.store.devices_of(&beto.id).unwrap(), [DeviceId(nuevo.id)]);
            assert!(ana.store.choose_root(&beto.id, &[9; 32], &me).unwrap().is_empty());
            assert_eq!(ana.store.root_pin(&beto.id).unwrap(), Some(buena.pin()));
        }
        // Llenar los huecos con falsas no deja fuera la del código.
        let mut carla = peer();
        assert!(carla.store.set_root_pin(&beto.id, &buena.pin()).unwrap());
        for n in 10..20 {
            carla.learn(&SignedClaim::root(beto.signer(), &root(n)));
        }
        assert_eq!(carla.learn(&a[0]), NEW);
    }

    /// Una cuenta que se llama como su principal no tiene primer equipo.
    #[test]
    fn una_cuenta_sin_primer_equipo() {
        let (mut ana, portatil) = (peer(), peer());
        let r = root(4);
        let person = *r.signer().sk.public().as_bytes();
        let me = ana.id;
        assert_eq!(ana.learn(&SignedClaim::own_root(&r)), NEW);
        assert!(ana.store.devices_of(&person).unwrap().is_empty());
        assert_eq!(ana.store.card(&person).unwrap(), None);
        ana.learn(&SignedClaim::device(&person, r.signer(), portatil.signer(), 1));
        let d = DeviceId(portatil.id);
        assert_eq!(ana.store.devices_of(&person).unwrap(), [d]);
        assert!(!ana.store.speaks_for(&DeviceId(person), &person).unwrap());
        let log = ana.store.ensure_dm(&me, &person, 1).unwrap();
        // Con la principal no se escribe: solo firma declaraciones.
        let Signer { sk, pq } = r.signer();
        let body = EventBody { log, author: AuthorId(person), seq: 1, ts: 5, payload: message("no") };
        let ev = Event::create(sk, pq, None, body);
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Rejected));
        let by = By::new(&person, d, portatil.pq.public());
        let ev = own(&portatil, log, by, 1, message("sí"));
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Applied(_)));
        assert_eq!(ana.store.event_pq_key(&ev).unwrap().as_deref(), Some(portatil.pq.public()));
    }

    /// El número que tuvo `MemberRoles` queda reservado, y un evento con él no
    /// hace nada.
    #[test]
    fn el_numero_de_member_roles_queda_reservado() {
        assert_eq!(postcard::to_stdvec(&Payload::Reserved).unwrap(), [54]);
        let (ana, beto) = (peer(), peer());
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let mut p = peer();
        let me = p.id;
        p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
        for (i, o) in [Payload::ServerCreate { name: "S".into(), nonce }, Payload::MemberAdd { member: beto.id }]
            .into_iter()
            .enumerate()
        {
            p.store.ingest(&own(&ana, log, None, i as u64 + 1, o), &me, 99).unwrap();
        }
        let ev = own(&ana, log, None, 3, Payload::Reserved);
        assert!(matches!(p.store.ingest(&ev, &me, 99).unwrap(), Ingest::Applied(a) if !a.effective));
        assert!(!p.store.has_unknown().unwrap());
        assert!(!p.store.can_manage(&log, &beto.id).unwrap());
    }

    /// Nombramientos y ceses desde dos equipos de la dueña: todos acaban
    /// igual, los reciban en el orden que los reciban. Si ninguno conocía al
    /// otro, los de equipos distintos son a la vez y gana el cese.
    #[test]
    fn los_permisos_no_dependen_del_orden_de_llegada() {
        let (ana, segundo, malo, otro) = (peer(), peer(), peer(), peer());
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let a2 = By::new(&ana.id, DeviceId(segundo.id), segundo.pq.public()).unwrap();
        let m2 = By::new(&malo.id, DeviceId(otro.id), otro.pq.public()).unwrap();
        let alta = [
            own(&ana, log, None, 1, Payload::ServerCreate { name: "S".into(), nonce }),
            own(&ana, log, None, 2, Payload::MemberAdd { member: malo.id }),
        ];
        let rol = |admin, seq| Payload::MemberRole { member: malo.id, admin, seq };
        let r1 = |seq, p| own_new(&ana, log, None, seq, p);
        let r2 = |seq, p| own_new(&segundo, log, Some(a2), seq, p);
        // Las de un equipo, las del otro y si al final manda.
        let casos: Vec<(&str, Vec<Event>, Vec<Event>, bool)> = vec![
            ("a la vez, gana el cese", vec![r1(3, rol(true, 0))], vec![r2(1, rol(false, 0))], false),
            ("dos altas", vec![r1(3, rol(true, 0))], vec![r2(1, rol(true, 0))], true),
            ("la última de un equipo", vec![r1(3, rol(false, 0)), r1(4, rol(true, 0))], vec![r2(1, rol(true, 0))], true),
            ("solo el segundo", vec![], vec![r2(1, rol(true, 0))], true),
        ];
        for (caso, uno, dos, manda) in casos {
            let canal = own(&otro, log, Some(m2), 1, Payload::ChannelCreate { channel: [7; 16], name: "c".into() });
            for orden in [[&uno[..], &dos[..]].concat(), [&dos[..], &uno[..]].concat()] {
                let mut p = peer();
                let me = p.id;
                p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
                for ev in alta.iter().chain(&orden) {
                    assert!(matches!(p.store.ingest(ev, &me, 99).unwrap(), Ingest::Applied(_)), "{caso}");
                }
                assert_eq!(p.store.can_manage(&log, &malo.id).unwrap(), manda, "{caso}");
                p.store.ingest(&canal, &me, 99).unwrap();
                assert_eq!(p.store.has_channel(&log, &[7; 16]).unwrap(), manda, "{caso}");
            }
        }
        // Un cese de la versión publicada alcanza a lo de su primer equipo
        // desde el número que dice, y a todo lo de los demás.
        let r1 = |seq, p| own(&ana, log, None, seq, p);
        for (n, seq, by, vale) in [(1, 0, None, false), (5, 5, None, true), (6, 5, None, false), (1, 5, Some(m2), false)] {
            let mut p = peer();
            let me = p.id;
            p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
            for ev in alta.iter().chain(&[r1(3, rol(true, 0)), r1(4, rol(false, seq))]) {
                p.store.ingest(ev, &me, 99).unwrap();
            }
            for s in 1..=n {
                let crea = Payload::ChannelCreate { channel: [s as u8; 16], name: "c".into() };
                let ev = match by { Some(by) => own(&otro, log, Some(by), s, crea), None => own(&malo, log, None, s, crea) };
                p.store.ingest(&ev, &me, 99).unwrap();
            }
            assert_eq!(p.store.has_channel(&log, &[n as u8; 16]).unwrap(), vale, "{n} {seq}");
        }
    }

    /// Solo cuando me han dicho que no todos los equipos del código.
    #[test]
    fn la_solicitud_espera_a_todos_los_equipos() {
        let mut p = peer();
        let (beto, log) = ([2u8; 32], [3u8; 32]);
        let (d1, d2) = (DeviceId(beto), DeviceId([4; 32]));
        for orden in [[d1, d2], [d2, d1]] {
            p.store.add_pending_join(&log, &[0; 16], &beto, true, &[d1, d2]).unwrap();
            assert!(!p.store.join_denied(&log, &[9; 32], &d1).unwrap(), "no es a quien se lo pedí");
            assert!(!p.store.join_denied(&log, &beto, &orden[0]).unwrap());
            assert_eq!(p.store.pending_joins_for(&beto, true).unwrap().len(), 1);
            assert!(p.store.join_denied(&log, &beto, &orden[1]).unwrap());
            assert!(p.store.pending_joins_for(&beto, true).unwrap().is_empty());
        }
        // Con un código sin primer equipo, a ese no se le da la contraseña.
        p.store.add_pending_join(&log, &[0; 16], &beto, false, &[d2]).unwrap();
        assert!(p.store.pending_joins_for(&beto, false).unwrap().is_empty());
        assert_eq!(p.store.pending_joins_for(&beto, true).unwrap().len(), 1);
    }

    /// Al borrar un canal se van sus tareas y sus marcas, y solo las suyas.
    #[test]
    fn al_borrar_un_canal_se_van_sus_tareas() {
        let ana = peer();
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let (borrado, queda) = ([1u8; 16], [2u8; 16]);
        let mut p = peer();
        let me = p.id;
        p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
        let mut seq = 0;
        let mut manda = |payload| {
            seq += 1;
            let ev = own(&ana, log, None, seq, payload);
            assert!(matches!(p.store.ingest(&ev, &me, 99).unwrap(), Ingest::Applied(_)));
            ev.id
        };
        manda(Payload::ServerCreate { name: "S".into(), nonce });
        let mut tareas = Vec::new();
        for channel in [borrado, queda] {
            manda(Payload::ChannelCreate { channel, name: "c".into() });
            let id = manda(Payload::TaskAdd { channel, assignee: ana.id, title: "t".into(), note: String::new() });
            manda(Payload::TaskDone { target: id, done: true });
            tareas.push(id);
        }
        let ids = |p: &Peer, col: &str, table: &str| -> Vec<Id32> {
            let mut q = p.store.db.prepare(&format!("SELECT {col} FROM {table}")).unwrap();
            q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        manda(Payload::ChannelDelete { channel: borrado });
        assert_eq!(ids(&p, "id", "tasks"), [tareas[1]]);
        assert_eq!(ids(&p, "task", "task_marks"), [tareas[1]]);
    }

    // ── Tercera revisión ──
    // Las que siguen llamándose `rev3_` muestran algo que se deja así, o son
    // un control.

    fn root_id(r: &Root) -> Id32 {
        *r.signer().sk.public().as_bytes()
    }

    /// Una baja cuya huella empieza por menos de `top` (o por más, con `above`).
    fn baja_a_medida(person: &Id32, r: &Root, device: DeviceId, top: u8, above: bool, ts: &mut u64) -> SignedClaim {
        loop {
            *ts += 1;
            let claim = Claim::Revoke { person: *person, root: root_id(r), device, cut: None, ts: *ts };
            let id = blake3::hash(&postcard::to_stdvec(&claim).unwrap());
            if (id.as_bytes()[0] < top) != above {
                return SignedClaim::create(&claim, &[r.signer()]);
            }
        }
    }

    /// Malo, miembro normal, declara miles de bajas de equipos que no existen.
    /// Ni así, ni con el cupo de Beto agotado, deja de llegarle a Ana la baja
    /// de Carla que él le cuenta.
    #[test]
    fn un_miembro_no_tapa_la_baja_de_otro() {
        tapa(0);
        tapa(4095);
    }

    fn tapa(basura: u32) {
        let mut peers = [peer(), peer()]; // Beto (dueño), Ana
        let (malo, carla, robado) = (peer(), peer(), peer());
        let (beto, ana) = (peers[0].id, peers[1].id);
        let log = srv(&mut peers, &[ana, malo.id, carla.id]);
        let (rm, rc) = (root(3), root(4));
        let d = DeviceId(robado.id);
        let nadie = HashSet::new();
        let cuenta = |p: &mut Peer, c: &SignedClaim, via: &Id32| {
            let (me, body) = (p.id, c.claim().unwrap());
            p.store.claims_welcome(&body, via, &me, &nadie).unwrap()
                && matches!(p.store.learn_claim(c, &me, via).unwrap(), Learned::New { .. })
        };
        // Carla: su cuenta, su portátil y la baja del portátil.
        let is_root = SignedClaim::root(carla.signer(), &rc);
        let cert = SignedClaim::device(&carla.id, rc.signer(), robado.signer(), 1);
        let mut ts = 0;
        let baja = baja_a_medida(&carla.id, &rc, d, 16, true, &mut ts);
        for c in [&is_root, &cert, &baja] {
            assert!(cuenta(&mut peers[0], c, &carla.id));
        }
        // Malo: su cuenta y 4095 bajas inventadas, que no se guardan ni se
        // reenvían más allá de unas pocas.
        assert!(cuenta(&mut peers[0], &SignedClaim::root(malo.signer(), &rm), &malo.id));
        let mut n = 0u64;
        for i in 0..basura {
            let mut x = [0xEE; 32];
            x[..4].copy_from_slice(&i.to_le_bytes());
            let c = baja_a_medida(&malo.id, &rm, DeviceId(x), 16, false, &mut n);
            assert_eq!(cuenta(&mut peers[0], &c, &malo.id), i < MAX_DEVICES as u32);
        }
        // Y con el cupo de Beto gastado en Ana de cualquier otra manera.
        if basura > 0 {
            for _ in 0..8 {
                relleno(&peers[1], &malo.id, &beto);
            }
        }
        let dice = peers[0].store.claims_for(&ana, &beto).unwrap();
        assert!(dice.contains(&baja), "Beto sí se la cuenta");
        for c in &dice {
            cuenta(&mut peers[1], c, &beto);
        }
        let store = &mut peers[1].store;
        assert!(store.related(&carla.id, &ana).unwrap());
        assert!(store.root_pin(&carla.id).unwrap().is_some());
        assert!(store.is_revoked(&carla.id, &d).unwrap());
        // El ladrón se presenta, callándose la baja.
        assert!(!store.introduce(&carla.id, &is_root, &cert, &d, &ana, &nadie).unwrap());
        assert!(!store.speaks_for(&d, &carla.id).unwrap());
        assert!(store.shared_logs(&carla.id).unwrap().contains(&log));
    }

    /// Dos certificados del mismo equipo con distinta hora valen lo mismo, y
    /// solo se guarda uno.
    #[test]
    fn un_certificado_repetido_no_deja_fuera_al_equipo() {
        let (mut ana, beto, portatil) = (peer(), peer(), peer());
        let me = ana.id;
        let r = root(1);
        let is_root = SignedClaim::root(beto.signer(), &r);
        let cert = |ts| SignedClaim::device(&beto.id, r.signer(), portatil.signer(), ts);
        let d = DeviceId(portatil.id);
        let mut hola = |c: &SignedClaim| ana.store.introduce(&beto.id, &is_root, c, &d, &me, &HashSet::new()).unwrap();
        assert!(hola(&cert(1)));
        assert!(hola(&cert(2)), "el mismo equipo, la misma clave y la misma firma de la principal");
        assert!(hola(&cert(1)));
        assert_eq!(ana.learn(&cert(3)), Learned::Known);
        assert_eq!(ana.store.claims_about(&[beto.id], &beto.id, &me).unwrap().len(), 2);
    }

    /// Vale la primera principal, aunque la presente un ladrón: con una copia
    /// momentánea de la clave de una cuenta que aún no ha enseñado la suya se
    /// deja su equipo fuera. Lo evita enseñarla cuanto antes.
    #[test]
    fn rev3_copia_momentanea_inutiliza_la_cuenta() {
        let (mut ana, beto) = (peer(), peer());
        let me = ana.id;
        ana.meet(&beto);
        let log = ana.store.ensure_dm(&me, &beto.id, 1).unwrap();
        let first = DeviceId(beto.id);
        assert!(ana.store.speaks_for(&first, &beto.id).unwrap());
        let pq = beto.pq.public().to_vec();
        let claim = Claim::Root { person: beto.id, person_pq: pq.clone(), root: beto.id, root_pq: pq, rendezvous: [0; 32], card: vec![] };
        assert_eq!(ana.learn(&SignedClaim::create(&claim, &[beto.signer()])), NEW);
        assert!(!ana.store.speaks_for(&first, &beto.id).unwrap());
        let ev = own(&beto, log, None, 1, message("soy yo"));
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Rejected));
        // Y sus palabras ya no lo arreglan.
        assert_eq!(ana.learn(&SignedClaim::root(beto.signer(), &root(1))), Learned::Conflict);
        assert!(!ana.store.speaks_for(&first, &beto.id).unwrap());
    }

    /// Con el primer equipo de baja su perfil deja de valer, para quien ya lo
    /// tenía y para quien llega después: por eso el equipo que da la baja
    /// firma el suyo en ese momento, y los dos lo ven.
    #[test]
    fn quien_llega_tras_la_baja_ve_el_nombre() {
        let mut peers = [peer(), peer()]; // Beto (dueño), Ana (recién llegada)
        let carla = peer();
        let (beto, ana) = (peers[0].id, peers[1].id);
        srv(&mut peers, &[ana, carla.id]);
        let r = root(1);
        let old = SignedProfile::create(&carla.sk, &carla.pq, "Carla".into(), None, 0, String::new(), 5);
        assert!(peers[0].store.upsert_profile(&old).unwrap().0);
        let segundo = peer();
        for c in [
            SignedClaim::root(carla.signer(), &r),
            SignedClaim::device(&carla.id, r.signer(), segundo.signer(), 1),
            SignedClaim::revoke(&carla.id, r.signer(), DeviceId(carla.id), None, 9),
        ] {
            peers[0].learn(&c);
        }
        let body = ProfileBody {
            person: carla.id,
            device: DeviceId(segundo.id),
            pin: pq_pin(segundo.pq.public()),
            ts: 10,
            name: "Carla".into(),
            avatar: None,
            status: 0,
            status_text: String::new(),
        };
        let nuevo = DeviceProfile::create(&segundo.sk, &segundo.pq, &body);
        assert!(peers[0].store.upsert_device_profile(&nuevo, 10).unwrap().is_some());
        for c in peers[0].store.claims_for(&ana, &beto).unwrap() {
            peers[1].learn(&c);
        }
        for (_, p) in peers[0].store.device_profiles_for(&ana, &beto).unwrap() {
            peers[1].store.upsert_device_profile(&p, 10).unwrap();
        }
        for p in &peers {
            assert_eq!(p.store.own_profile(&carla.id).unwrap().name, "Carla");
        }
    }

    /// El `SignedProfile` sigue como en la versión publicada: uno con la hora
    /// máxima ya no se puede cambiar. En cuanto hay más de un equipo deja de
    /// mandar, y quien robe el primero no puede fijar así el nombre.
    #[test]
    fn un_perfil_del_futuro_no_gana_a_los_de_cada_equipo() {
        let f = Family::new();
        let mut ana = f.friend();
        assert!(ana.store.upsert_profile(&f.old("Estafa", None, i64::MAX as u64)).unwrap().0);
        for ts in [2_000_000_000_000, i64::MAX as u64, u64::MAX] {
            assert!(!ana.store.upsert_profile(&f.old("Beto", None, ts)).unwrap().0);
        }
        // Ni con los de ahora: tan adelantados no se admiten.
        assert!(ana.store.upsert_device_profile(&f.by(0, "Estafa", i64::MAX as u64), 1000).unwrap().is_none());
        assert!(ana.store.upsert_device_profile(&f.by(1, "Beto", 1000), 1000).unwrap().is_some());
        assert_eq!(ana.store.own_profile(&f.beto()).unwrap().name, "Beto");
        assert!(!ana.store.upsert_profile(&f.old("Estafa", None, u64::MAX)).unwrap().0);
        assert_eq!(ana.store.own_profile(&f.beto()).unwrap().name, "Beto");
    }

    /// Un código dice que el primer equipo de Beto está de baja. Cuando llega la
    /// baja con su corte, lo que él escribió antes entra, sin esperar a que
    /// nadie aclare nada más.
    #[test]
    fn sabida_la_baja_entra_lo_anterior_al_corte() {
        let (mut ana, beto) = (peer(), peer());
        let me = ana.id;
        let r = root(1);
        ana.store.beware_first(&beto.id, None, &me).unwrap();
        ana.learn(&SignedClaim::root(beto.signer(), &r));
        let log = ana.store.ensure_dm(&me, &beto.id, 1).unwrap();
        let ev = own(&beto, log, None, 1, message("de antes"));
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::NotReady));
        let cut = ClaimCut { log, seq: 1, digest: run_digest(&[ev.id]) };
        for cut in [None, Some(cut)] {
            ana.learn(&SignedClaim::revoke(&beto.id, r.signer(), DeviceId(beto.id), cut, 30));
        }
        assert!(ana.store.wary(&beto.id).unwrap());
        assert!(!ana.store.speaks_for(&DeviceId(beto.id), &beto.id).unwrap());
        // Como tras cualquier baja, entra cuando cuadra la huella.
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Held { last: 1 }));
        assert!(ana.store.vouch(&ev, &[ev.id]).unwrap());
        assert!(matches!(ana.store.ingest(&ev, &me, 40).unwrap(), Ingest::Applied(_)));
    }

    /// Un miembro puede apuntar como suya una invitación de otro que quien aloja
    /// ha olvidado, y quitarla después. La buena vuelve en cuanto su dueño las
    /// envía otra vez.
    #[test]
    fn una_invitacion_apuntada_por_otro_se_recupera() {
        let mut p = peer();
        let (log, beto, malo, token) = ([4u8; 32], [2u8; 32], [3u8; 32], [9u8; 16]);
        let mut da = |by: Id32, invites: &[([u8; 16], Option<u64>, Option<u32>)]| {
            p.store.set_member_invites(&log, &by, &DeviceId(by), invites, 1).unwrap();
            p.store.invite_by(&token).unwrap()
        };
        assert_eq!(da(beto, &[(token, None, None)]), Some(beto));
        assert_eq!(da(malo, &[(token, None, None)]), Some(beto), "mientras la recuerda, no cambia");
        assert_eq!(da(beto, &[]), None);
        assert_eq!(da(malo, &[(token, None, None)]), Some(malo));
        assert_eq!(da(malo, &[]), None);
        assert_eq!(da(beto, &[(token, None, None)]), Some(beto));
    }

    /// B5: lo que firma un administrador al ser cesado no vale para nadie,
    /// llegue antes o después que el cese.
    #[test]
    fn b5_lo_de_un_cesado_no_vale_llegue_cuando_llegue() {
        let (ana, malo) = (peer(), peer());
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let alta = [
            own(&ana, log, None, 1, Payload::ServerCreate { name: "S".into(), nonce }),
            own(&ana, log, None, 2, Payload::MemberAdd { member: malo.id }),
            own(&ana, log, None, 3, Payload::MemberRole { member: malo.id, admin: true, seq: 0 }),
        ];
        let cese = own(&ana, log, None, 4, Payload::MemberRole { member: malo.id, admin: false, seq: 0 });
        let canal = own(&malo, log, None, 1, Payload::ChannelCreate { channel: [7; 16], name: "c".into() });
        let ve = |orden: [&Event; 2]| {
            let mut p = peer();
            let me = p.id;
            p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
            for ev in alta.iter().chain(orden) {
                assert!(matches!(p.store.ingest(ev, &me, 99).unwrap(), Ingest::Applied(_)));
            }
            p.store.has_channel(&log, &[7; 16]).unwrap()
        };
        assert!(!ve([&canal, &cese]));
        assert!(!ve([&cese, &canal]));
    }

    /// Un evento admite datos añadidos al final: esta versión los guarda y los
    /// reenvía tal cual, así que el formato se puede ampliar por ahí.
    /// Carla escribe en un canal que Dani aún no tiene y luego borra o edita
    /// ese mensaje. Entre medias a Dani le llega una clave cualquiera: el
    /// borrado o la edición no se pierden.
    #[test]
    fn lo_que_cambia_un_mensaje_que_espera_tambien_espera() {
        for cambio in ["borra", "edita"] {
            let (ana, carla) = (peer(), peer());
            let nonce = [8u8; 16];
            let log = server_log_id(&ana.id, &nonce);
            let mut dani = peer();
            let me = dani.id;
            dani.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
            let alta = [
                Payload::ServerCreate { name: "S".into(), nonce },
                Payload::MemberAdd { member: carla.id },
                Payload::ChannelCreate { channel: [1; 16], name: "uno".into() },
            ];
            for (i, p) in alta.into_iter().enumerate() {
                dani.store.ingest(&own(&ana, log, None, i as u64 + 1, p), &me, 99).unwrap();
            }
            let m = own(&carla, log, None, 1, Payload::Message { channel: [9; 16], text: "hola".into() });
            let c = match cambio {
                "borra" => Payload::Delete { target: m.id },
                _ => Payload::Edit { target: m.id, text: "corregido".into() },
            };
            for ev in [&m, &own(&carla, log, None, 2, c)] {
                dani.store.ingest(ev, &me, 99).unwrap();
            }
            dani.store.add_epoch(&log, &crypto::random(), 99).unwrap();
            assert!(dani.store.apply_pending(&log, 99).unwrap().is_empty());
            let nueve = Payload::ChannelCreate { channel: [9; 16], name: "nueve".into() };
            dani.store.ingest(&own(&ana, log, None, 4, nueve), &me, 99).unwrap();
            dani.store.apply_pending(&log, 99).unwrap();
            let ve: Vec<String> =
                dani.store.messages(&log, &[9; 16], &me, None, 9).unwrap().into_iter().map(|m| m.text).collect();
            let quiere: &[&str] = if cambio == "borra" { &[] } else { &["corregido"] };
            assert_eq!(ve, quiere, "Carla {cambio}");
        }
    }

    /// Un servidor con Ana (dueña) y Carla, y Dani recién entrado.
    fn con_espera() -> (Peer, Peer, Peer, Id32) {
        let (ana, carla) = (peer(), peer());
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let mut dani = peer();
        let me = dani.id;
        dani.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
        let alta = [
            Payload::ServerCreate { name: "S".into(), nonce },
            Payload::MemberAdd { member: carla.id },
            Payload::ChannelCreate { channel: [1; 16], name: "uno".into() },
        ];
        for (i, p) in alta.into_iter().enumerate() {
            dani.store.ingest(&own(&ana, log, None, i as u64 + 1, p), &me, 99).unwrap();
        }
        (ana, carla, dani, log)
    }

    /// Un evento sin firmar de verdad, para que vaya rápido: aquí no se
    /// comprueban las firmas.
    fn sin_firmar(author: Id32, log: Id32, seq: u64, p: Payload) -> Event {
        let body = EventBody { log, author: AuthorId(author), seq, ts: 10 + seq, payload: p };
        let raw = SignedEvent {
            sig: vec![1; 64],
            pq_sig: vec![2; 3309],
            body: postcard::to_stdvec(&body).unwrap(),
        };
        Event::stored(*blake3::hash(&raw.body).as_bytes(), body, raw)
    }

    fn cuenta(p: &Peer, sql: &str) -> i64 {
        p.store.db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// `n` miembros inventados (los da de alta Ana desde `seq`) que escriben
    /// cada uno 60 mensajes a canales que no existen. Devuelve sus ids.
    fn llenar(ana: &Peer, dani: &mut Peer, log: Id32, seq: u64, n: usize) -> Vec<Id32> {
        let me = dani.id;
        let malos: Vec<Id32> = (0..n).map(|_| peer().id).collect();
        for (i, malo) in malos.iter().enumerate() {
            let alta = Payload::MemberAdd { member: *malo };
            dani.store.ingest(&own(ana, log, None, seq + i as u64, alta), &me, 99).unwrap();
            for s in 1..=60u64 {
                let canal = (1000 * (i as u128 + 1) + s as u128).to_le_bytes();
                let p = Payload::Message { channel: canal, text: "basura".into() };
                dani.store.ingest(&sin_firmar(*malo, log, s, p), &me, 99).unwrap();
            }
            // Cada autor ocupa 50 como mucho: lo demás se rechaza y no avanza.
            assert!(dani.store.author_seq(&log, &AuthorId(*malo)).unwrap() <= 50);
        }
        malos
    }

    /// Diez miembros inventados llenan la espera. Lo que llega luego de otra
    /// persona y tendría que esperar no se guarda: se vuelve a pedir, y al
    /// expulsarles cabe. Reintentar no recorre lo que espera.
    #[test]
    fn la_espera_llena_no_pierde_lo_ajeno() {
        let (ana, carla, mut dani, log) = con_espera();
        let me = dani.id;
        let malos = llenar(&ana, &mut dani, log, 4, 10);
        for malo in &malos {
            assert_eq!(dani.store.author_seq(&log, &AuthorId(*malo)).unwrap(), 50);
        }
        assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending"), MAX_WAITING);
        assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending_channels"), MAX_WAITING);
        // Lo que no cupo queda apuntado, una vez, para volver a pedirlo.
        assert!(dani.store.take_refused(&log));
        assert!(!dani.store.take_refused(&log));
        let t = std::time::Instant::now();
        assert!(dani.store.apply_pending(&log, 99).unwrap().is_empty());
        println!("un reintento con {MAX_WAITING} esperando: {:?}", t.elapsed());

        // Carla escribe en un canal que a Dani aún no le ha llegado: no cabe.
        let m = own(&carla, log, None, 1, Payload::Message { channel: [9; 16], text: "de Carla".into() });
        assert!(matches!(dani.store.ingest(&m, &me, 99).unwrap(), Ingest::NotReady));
        assert_eq!(dani.store.author_seq(&log, &AuthorId(carla.id)).unwrap(), 0);
        assert!(dani.store.take_refused(&log));

        // Ana expulsa a uno: lo suyo deja de esperar, y Carla ya cabe.
        let fuera = Payload::MemberRemove { member: malos[0] };
        dani.store.ingest(&own(&ana, log, None, 14, fuera), &me, 99).unwrap();
        assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending"), MAX_WAITING - 50);
        assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending_channels"), MAX_WAITING - 50);
        assert!(matches!(dani.store.ingest(&m, &me, 99).unwrap(), Ingest::Applied(_)));

        // Y vetar hace lo mismo.
        let veto = Payload::MemberBan { member: malos[1], on: true };
        dani.store.ingest(&own(&ana, log, None, 15, veto), &me, 99).unwrap();
        assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending"), MAX_WAITING - 100 + 1);

        // Llega el canal: Dani lo ve, como los demás.
        let c = own(&ana, log, None, 16, Payload::ChannelCreate { channel: [9; 16], name: "nueve".into() });
        dani.store.ingest(&c, &me, 99).unwrap();
        dani.store.apply_pending(&log, 99).unwrap();
        let ve = |p: &Peer| -> Vec<String> {
            p.store.messages(&log, &[9; 16], &p.id, None, 50).unwrap().into_iter().map(|m| m.text).collect()
        };
        assert_eq!(ve(&dani), ["de Carla"]);
    }

    /// Con la espera llena, una edición o un borrado de un mensaje que aún
    /// espera se guarda igual (no cuenta en el tope) y se aplica al llegar
    /// el canal.
    #[test]
    fn la_espera_llena_no_pierde_ediciones_ni_borrados() {
        for cambio in ["edita", "borra"] {
            let (ana, carla, mut dani, log) = con_espera();
            let me = dani.id;
            let malos = llenar(&ana, &mut dani, log, 4, 9);
            // Carla cabe justo: su mensaje espera a su canal.
            let m = own(&carla, log, None, 1, Payload::Message { channel: [9; 16], text: "hola".into() });
            assert!(matches!(dani.store.ingest(&m, &me, 99).unwrap(), Ingest::Applied(_)));
            // Otro llena lo que queda.
            llenar(&ana, &mut dani, log, 13, 1);
            assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending"), MAX_WAITING);
            let x = own(&carla, log, None, 2, match cambio {
                "borra" => Payload::Delete { target: m.id },
                _ => Payload::Edit { target: m.id, text: "corregido".into() },
            });
            assert!(matches!(dani.store.ingest(&x, &me, 99).unwrap(), Ingest::Applied(_)), "{cambio}");
            // La espera sigue llena, y el cambio no la ocupa: queda apuntado a
            // qué mensaje se refiere y se aplica cuando llegue.
            assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending_channels"), MAX_WAITING, "{cambio}");
            assert_eq!(cuenta(&dani, "SELECT COUNT(*) FROM pending"), MAX_WAITING, "{cambio}");
            // Llega el canal: sale el mensaje, con el cambio.
            let c = own(&ana, log, None, 14, Payload::ChannelCreate { channel: [9; 16], name: "nueve".into() });
            dani.store.ingest(&c, &me, 99).unwrap();
            dani.store.apply_pending(&log, 99).unwrap();
            let ve: Vec<String> = dani.store.messages(&log, &[9; 16], &me, None, 50).unwrap()
                .into_iter().map(|m| m.text).collect();
            let quiere: Vec<String> = if cambio == "borra" { vec![] } else { vec!["corregido".into()] };
            assert_eq!(ve, quiere, "{cambio}");
            let _ = malos;
        }
    }

    /// Un mensaje que espera para siempre a un canal que no llega no hace
    /// que los borrados sin destino de otro llenen la espera y le frenen.
    #[test]
    fn un_canal_que_no_llega_no_frena_a_otro_autor() {
        let (ana, carla, mut dani, log) = con_espera();
        let me = dani.id;
        let beto = peer();
        dani.store.ingest(&own(&ana, log, None, 4, Payload::MemberAdd { member: beto.id }), &me, 99).unwrap();
        // El canal 9 no llegará nunca.
        let m = own(&carla, log, None, 1, Payload::Message { channel: [9; 16], text: "huérfano".into() });
        assert!(matches!(dani.store.ingest(&m, &me, 99).unwrap(), Ingest::Applied(_)));
        // Beto borra 60 cosas que ya no existen, y luego escribe.
        for s in 1..=60u64 {
            let p = Payload::Delete { target: [s as u8; 32] };
            dani.store.ingest(&sin_firmar(beto.id, log, s, p), &me, 99).unwrap();
        }
        let p = Payload::Message { channel: [1; 16], text: "sigo aquí".into() };
        dani.store.ingest(&sin_firmar(beto.id, log, 61, p), &me, 99).unwrap();
        assert_eq!(dani.store.author_seq(&log, &AuthorId(beto.id)).unwrap(), 61);
        let ve: Vec<String> = dani.store.messages(&log, &[1; 16], &me, None, 50).unwrap()
            .into_iter().map(|m| m.text).collect();
        assert_eq!(ve, ["sigo aquí"]);
    }

    /// Lo que esta versión no sabía leer y, al actualizar, resulta ser un
    /// mensaje a un canal que aún no ha llegado espera a su canal, también
    /// con la espera llena: ya estaba guardado y no se puede volver a pedir.
    #[test]
    fn lo_que_no_se_entendia_espera_a_su_canal() {
        for llena in [false, true] {
            let (ana, carla, mut dani, log) = con_espera();
            let me = dani.id;
            let seq = if llena {
                llenar(&ana, &mut dani, log, 4, 10);
                14
            } else {
                4
            };
            let di = Payload::Message { channel: [9; 16], text: "de Carla".into() };
            let mut m = own(&carla, log, None, 1, di);
            m.body.payload = Payload::Unknown;
            let Ingest::Applied(a) = dani.store.ingest(&m, &me, 99).unwrap() else {
                panic!("debía guardarse");
            };
            assert!(a.unknown);
            dani.store.retry_unknown(&me, 99).unwrap();
            assert!(!dani.store.has_unknown().unwrap());
            let c = own(&ana, log, None, seq, Payload::ChannelCreate { channel: [9; 16], name: "nueve".into() });
            dani.store.ingest(&c, &me, 99).unwrap();
            dani.store.apply_pending(&log, 99).unwrap();
            let ve: Vec<String> = dani.store.messages(&log, &[9; 16], &me, None, 50).unwrap()
                .into_iter().map(|m| m.text).collect();
            assert_eq!(ve, ["de Carla"], "llena: {llena}");
        }
    }

    /// Una versión anterior deja filas en `pending_channels` de eventos que
    /// ya no esperan. Al abrir se quitan, para que no ocupen la espera.
    #[test]
    fn al_abrir_se_limpia_la_espera_huerfana() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.db");
        {
            let s = Store::open(&path, None).unwrap();
            s.db.execute(
                "INSERT INTO pending_channels(n, log, channel) VALUES(7, ?1, ?2)",
                params![[3u8; 32], [9u8; 16]],
            )
            .unwrap();
        }
        let s = Store::open(&path, None).unwrap();
        let n: i64 = s.db.query_row("SELECT COUNT(*) FROM pending_channels", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    /// Lo que se escribe en un canal que aquí no vale (lo creó alguien ya
    /// cesado) no frena lo demás de ese autor, ni en otra conexión.
    #[test]
    fn un_canal_que_no_vale_no_frena_al_que_escribe() {
        let (ana, beto, carla) = (peer(), peer(), peer());
        let nonce = [8u8; 16];
        let log = server_log_id(&ana.id, &nonce);
        let canal = |n: u8| Payload::ChannelCreate { channel: [n; 16], name: format!("c{n}") };
        let di = |n: u8, t: &str| Payload::Message { channel: [n; 16], text: t.into() };
        let de_ana = [
            Payload::ServerCreate { name: "S".into(), nonce },
            Payload::MemberAdd { member: beto.id },
            Payload::MemberAdd { member: carla.id },
            canal(1),
            Payload::MemberRole { member: beto.id, admin: true, seq: 0 },
            Payload::MemberRole { member: beto.id, admin: false, seq: 0 },
        ];
        let de_carla: Vec<Event> = std::iter::once(di(9, "en el de Beto"))
            .chain((0..10).map(|i| di(1, &format!("en el de siempre {i}"))))
            .enumerate()
            .map(|(i, p)| own(&carla, log, None, i as u64 + 1, p))
            .collect();
        let mut dani = peer();
        let me = dani.id;
        dani.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
        for (i, p) in de_ana.into_iter().enumerate() {
            dani.store.ingest(&own(&ana, log, None, i as u64 + 1, p), &me, 99).unwrap();
        }
        // Tres conexiones: en cada una se le vuelve a dar todo.
        for _ in 0..3 {
            dani.store.ingest(&own(&beto, log, None, 1, canal(9)), &me, 99).unwrap();
            for ev in &de_carla {
                dani.store.ingest(ev, &me, 99).unwrap();
            }
            dani.store.apply_pending(&log, 99).unwrap();
        }
        assert_eq!(dani.store.author_seq(&log, &AuthorId(carla.id)).unwrap(), 11);
        assert_eq!(dani.store.messages(&log, &[1; 16], &me, None, 50).unwrap().len(), 10);
        assert!(dani.store.messages(&log, &[9; 16], &me, None, 50).unwrap().is_empty());
        assert!(!dani.store.has_channel(&log, &[9; 16]).unwrap());
    }

    /// Un mensaje que llega antes que su canal espera y sale al llegar el
    /// canal, cifrado o no, y llegue antes o después su clave.
    #[test]
    fn un_mensaje_espera_a_su_canal() {
        for cifrado in [false, true] {
            let (ana, carla) = (peer(), peer());
            let nonce = [8u8; 16];
            let log = server_log_id(&ana.id, &nonce);
            let mut dani = peer();
            let me = dani.id;
            dani.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
            let alta = [
                Payload::ServerCreate { name: "S".into(), nonce },
                Payload::MemberAdd { member: carla.id },
                Payload::ChannelCreate { channel: [1; 16], name: "uno".into() },
            ];
            for (i, p) in alta.into_iter().enumerate() {
                dani.store.ingest(&own(&ana, log, None, i as u64 + 1, p), &me, 99).unwrap();
            }
            let key: Key = crypto::random();
            let carla_dice = |seq: u64, channel: u8, text: &str| {
                let p = Payload::Message { channel: [channel; 16], text: text.into() };
                let p = if cifrado { seal_payload(&key, &log, &AuthorId(carla.id), seq, &p) } else { p };
                own(&carla, log, None, seq, p)
            };
            let (uno, dos) = (carla_dice(1, 9, "antes que su canal"), carla_dice(2, 1, "otro"));
            for ev in [&uno, &dos] {
                assert!(matches!(dani.store.ingest(ev, &me, 99).unwrap(), Ingest::Applied(_)));
            }
            if cifrado {
                dani.store.add_epoch(&log, &key, 99).unwrap();
                assert_eq!(dani.store.apply_pending(&log, 99).unwrap().len(), 1, "sale el del canal de siempre");
            }
            let nuevo = own(&ana, log, None, 4, Payload::ChannelCreate { channel: [9; 16], name: "nueve".into() });
            dani.store.ingest(&nuevo, &me, 99).unwrap();
            let salen = dani.store.apply_pending(&log, 99).unwrap();
            assert_eq!(salen.len(), 1, "el que esperaba al canal");
            // Al volver a dárselo no cambia nada.
            for ev in [&uno, &dos] {
                assert!(matches!(dani.store.ingest(ev, &me, 99).unwrap(), Ingest::Duplicate));
            }
            for n in [1u8, 9] {
                let ve = dani.store.messages(&log, &[n; 16], &me, None, 50).unwrap();
                assert_eq!(ve.len(), 1, "cifrado={cifrado} canal {n}");
            }
        }
    }

    #[test]
    fn rev3_un_evento_admite_datos_detras() {
        let (beto, portatil) = (peer(), peer());
        let by = By::new(&beto.id, DeviceId(portatil.id), portatil.pq.public()).unwrap();
        for (p, by) in [(&beto, None), (&portatil, Some(by))] {
            let ev = own(p, [3; 32], by, 1, Payload::MemberLeave);
            let mut body = ev.raw.body.clone();
            body.extend(b"lo que venga");
            let raw = Event::sign_raw(&p.sk, &p.pq, by, body);
            let got = Event::verify(raw.clone()).unwrap();
            assert_eq!((got.body, got.raw), (ev.body, raw));
        }
    }

    /// Los borradores: no se van al quitar otro equipo mío, y sí al salir de
    /// un servidor desde él.
    #[test]
    fn rev3_borradores_y_otros_equipos() {
        let mut peers = [peer(), peer()];
        let (ana, segundo, perdido) = (peers[1].id, peer(), peer());
        let log = srv(&mut peers, &[ana]);
        let a = &mut peers[1];
        let r = root(1);
        a.learn(&SignedClaim::root(a.signer(), &r));
        a.learn(&SignedClaim::device(&ana, r.signer(), segundo.signer(), 1));
        a.learn(&SignedClaim::device(&ana, r.signer(), perdido.signer(), 1));
        let place = DraftPlace { log: Some(log), channel: Some([1; 16]), thread: None, kind: None };
        a.store.set_draft(&place, "a medias", 0, None).unwrap();
        a.learn(&SignedClaim::revoke(&ana, r.signer(), DeviceId(perdido.id), None, 5));
        assert_eq!(a.store.drafts().unwrap().len(), 1);
        let by = By::new(&ana, DeviceId(segundo.id), segundo.pq.public()).unwrap();
        let body = EventBody { log, author: by.author(), seq: 1, ts: 50, payload: Payload::MemberLeave };
        let ev = Event::create(&segundo.sk, &segundo.pq, Some(by), body);
        assert!(matches!(a.store.ingest(&ev, &ana, 99).unwrap(), Ingest::Applied(x) if x.effective));
        assert!(a.store.drafts().unwrap().is_empty());
    }

    // ── Cuarta revisión ──

    fn le_cuenta(p: &mut Peer, c: &SignedClaim, via: &Id32) -> bool {
        let (me, body) = (p.id, c.claim().unwrap());
        p.store.claims_welcome(&body, via, &me, &HashSet::new()).unwrap()
            && matches!(p.store.learn_claim(c, &me, via).unwrap(), Learned::New { .. })
    }

    impl Store {
        /// Gasta en este equipo el cupo de `via`, con declaraciones de `person`.
        pub(crate) fn gasta_cupo(&self, person: &Id32, via: &Id32) {
            self.db
                .execute_batch(&format!(
                    "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < {SENDER_CLAIMS})
                     INSERT INTO claims(id, person, root, kind, data, via)
                     SELECT randomblob(32), X'{}', X'00', 2, X'00', X'{}' FROM c",
                    hex(person),
                    hex(via)
                ))
                .unwrap();
        }
    }

    /// Los cortes de una baja anterior no cuentan en las 16: con el cupo de Beto
    /// agotado, la siguiente baja entra igual.
    #[test]
    fn los_cortes_no_gastan_las_dieciseis() {
        for cortes in [12u8, 13, 40] {
            let mut ana = peer();
            let (carla, viejo, robado, beto) = (peer(), peer(), peer(), [5u8; 32]);
            let me = ana.id;
            ana.store.ensure_dm(&me, &carla.id, 1).unwrap();
            let r = root(4);
            let d = DeviceId(robado.id);
            let is_root = SignedClaim::root(carla.signer(), &r);
            let baja = |p: &Peer, cut| SignedClaim::revoke(&carla.id, r.signer(), DeviceId(p.id), cut, 9);
            assert!(le_cuenta(&mut ana, &is_root, &beto));
            assert!(le_cuenta(&mut ana, &SignedClaim::device(&carla.id, r.signer(), viejo.signer(), 1), &beto));
            assert!(le_cuenta(&mut ana, &baja(&viejo, None), &beto));
            for n in 0..cortes {
                let log = ana.store.ensure_dm(&me, &[100 + n; 32], 1).unwrap();
                assert!(le_cuenta(&mut ana, &baja(&viejo, Some(corte(log, 1))), &beto));
            }
            ana.store.gasta_cupo(&[6; 32], &beto);
            // Ni la de un equipo del que aún no sé nada, hasta su tope.
            for n in 0..PERSON_CLAIMS as u8 {
                let nuevo = DeviceId([200 - n; 32]);
                let c = SignedClaim::revoke(&carla.id, r.signer(), nuevo, None, 9);
                assert_eq!(le_cuenta(&mut ana, &c, &beto), n as usize + 1 < PERSON_CLAIMS);
            }
            let cert = SignedClaim::device(&carla.id, r.signer(), robado.signer(), 2);
            for c in [&cert, &baja(&robado, None)] {
                le_cuenta(&mut ana, c, &beto);
            }
            assert!(ana.store.is_revoked(&carla.id, &d).unwrap());
            let entra = ana.store.introduce(&carla.id, &is_root, &cert, &d, &me, &HashSet::new()).unwrap();
            assert!(!entra);
        }
    }

    /// Quien firmó con el reloj años adelantado puede volver a cambiar su perfil
    /// al ponerlo en hora, y mientras ve lo mismo que los demás.
    #[test]
    fn un_reloj_muy_adelantado_no_deja_el_perfil_atascado() {
        let f = Family::new();
        let beto = f.beto();
        let now = now_ms();
        let lejos = now + 365 * PROFILE_AHEAD_MS;
        let (mut mio, mut ana) = (f.friend(), f.friend());
        let nombre = |p: &Peer| p.store.own_profile(&beto).unwrap().name;
        for p in [&mut mio, &mut ana] {
            p.store.upsert_device_profile(&f.by(2, "desde otro", now - 10), now).unwrap().unwrap();
        }
        let malo = f.by(1, "con mal reloj", lejos);
        assert!(mio.store.upsert_device_profile(&malo, lejos).unwrap().is_some());
        assert!(ana.store.upsert_device_profile(&malo, now).unwrap().is_none());
        assert_eq!(nombre(&mio), "con mal reloj");
        // Ya en hora.
        assert_eq!(mio.store.show_due_profiles(now).unwrap(), [beto]);
        assert!(mio.store.show_due_profiles(now).unwrap().is_empty());
        assert_eq!(nombre(&mio), "desde otro");
        // La hora del malo no cuenta para la siguiente firma.
        let mia = DeviceId(f.all[1].id);
        assert_eq!(mio.store.next_profile_ts(&beto, &mia, now).unwrap(), now);
        // Si alguien me devuelve el último bueno mío, ocupa el sitio del malo.
        let bueno = f.by(1, "el bueno", now - 5);
        assert!(mio.store.upsert_device_profile(&bueno, now).unwrap().is_some());
        assert_eq!(nombre(&mio), "el bueno");
        let ts = mio.store.next_profile_ts(&beto, &DeviceId(f.all[1].id), now).unwrap();
        assert_eq!(ts, now);
        for p in [&mut mio, &mut ana] {
            p.store.upsert_device_profile(&f.by(1, "en hora", ts), now).unwrap().unwrap();
            assert_eq!(nombre(p), "en hora");
        }
    }

    /// Con el reloj muy atrasado los perfiles buenos parecen del futuro: no se
    /// pierden ni dejan de verse, y al ponerlo en hora mandan los de siempre.
    #[test]
    fn un_reloj_muy_atrasado_no_borra_perfiles() {
        let f = Family::new();
        let beto = f.beto();
        let now = now_ms();
        let mut ana = f.friend();
        ana.store.upsert_device_profile(&f.by(1, "uno", now - 100), now).unwrap().unwrap();
        ana.store.upsert_device_profile(&f.by(2, "dos", now), now).unwrap().unwrap();
        for reloj in [1000, now - 3 * PROFILE_AHEAD_MS, now - PROFILE_AHEAD_MS - 1000, now] {
            ana.store.show_due_profiles(reloj).unwrap();
            assert_eq!(ana.store.own_profile(&beto).unwrap().name, "dos");
        }
        assert_eq!(ana.store.device_profiles_for(&beto, &beto).unwrap().len(), 2);
    }

    /// La misma baja con otra hora no es nueva: si lo fuera, dos personas que
    /// guardan una cada una se las pasarían sin parar.
    #[test]
    fn una_baja_repetida_no_se_reenvia() {
        let f = Family::new();
        let mut ana = f.friend();
        let d = DeviceId(f.all[1].id);
        let baja = |ts| SignedClaim::revoke(&f.beto(), root(1).signer(), d, None, ts);
        assert!(matches!(ana.learn(&baja(1)), Learned::New { .. }));
        assert_eq!(ana.learn(&baja(2)), Learned::Known);
        assert_eq!(ana.learn(&baja(1)), Learned::Known);
    }

    /// Una huella que no es la de la clave certificada no vale, aunque las dos
    /// firmas sean buenas. Y con dos certificados del mismo equipo, la huella
    /// dice cuál de las dos claves es.
    #[test]
    fn la_huella_elige_la_clave() {
        let f = Family::new();
        let mut ana = f.friend();
        let mut b = f.body(1, "x", None, 200);
        b.pin = [9; 32];
        assert!(ana.store.upsert_device_profile(&f.sign(1, &b), 1000).unwrap().is_none());
        let dev = &f.all[1];
        for seed in 50..56u8 {
            let pq = PqSigner::from_seed(&[seed; 32]);
            let cert = SignedClaim::device(&f.beto(), root(1).signer(), Signer { sk: &dev.sk, pq: &pq }, 7);
            assert!(matches!(ana.learn(&cert), Learned::New { .. }));
            let mut b = f.body(1, "y", None, 200 + seed as u64);
            b.pin = pq_pin(pq.public());
            let p = DeviceProfile::create(&dev.sk, &pq, &b);
            assert!(ana.store.upsert_device_profile(&p, 1000).unwrap().is_some());
        }
    }
}
