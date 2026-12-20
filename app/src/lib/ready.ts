// Lo que necesita un núcleo (`lib/web/pkg`) que lo conozca. Con uno anterior,
// un canal de vídeo nacería de texto, una skill como artículo y el conversor no
// se podría añadir, no se podría quitar un servidor de la lista y lo que se
// escribe solo duraría hasta recargar. Para no ofrecer alguna, ponla a `false`.
export const READY: {
  video: boolean;
  skills: boolean;
  converter: boolean;
  hideServers: boolean;
  drafts: boolean;
} = {
  video: true,
  skills: true,
  converter: true,
  hideServers: true,
  drafts: true,
};
