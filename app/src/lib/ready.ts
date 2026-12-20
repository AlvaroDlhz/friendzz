// Lo que la interfaz ya sabe hacer pero el núcleo compilado para el navegador
// (`lib/web/pkg`) aún no. Con un núcleo anterior, un canal de vídeo nacería de
// texto, una skill como artículo y el conversor no se podría añadir: hasta
// probarlo con el bueno, no se ofrece.
export const READY: { video: boolean; skills: boolean; converter: boolean } = {
  video: true,
  skills: true,
  converter: true,
};
