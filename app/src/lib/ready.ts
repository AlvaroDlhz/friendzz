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
  devices: boolean;
} = {
  video: true,
  skills: true,
  converter: true,
  hideServers: true,
  drafts: true,
  // Cuenta en varios dispositivos: pantallas con datos de prueba, sin motor.
  // Solo en desarrollo y con `?dispositivos` en la dirección; en la web
  // publicada `import.meta.env.DEV` es falso y no se enciende nunca.
  devices: import.meta.env.DEV && new URLSearchParams(location.search).has('dispositivos'),
};
