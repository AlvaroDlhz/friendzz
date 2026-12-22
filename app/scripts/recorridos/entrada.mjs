// La animación de entrada y las siluetas de carga, con perfiles inventados.
// `anchos`, `variantes` y `tableta` la fotografían en instantes exactos; `casos`
// y `tactil` comprueban que se puede saltar y no estorba; `siluetas` abre lo que
// carga dentro de la app, una cosa a una.
//
// partes: anchos variantes casos-1 casos-2 tableta siluetas
import { corre } from './entrada/corre.mjs';

const PARTES = {
  anchos: [
    ['cuadros', 'album', 1024, 700],
    ['cuadros', 'album', 1280, 800],
    ['cuadros', 'album', 1440, 900],
    ['cuadros', 'album', 1920, 1080],
  ],
  variantes: [
    ['cuadros', 'vacio', 1440, 900],
    ['cuadros', 'album', 1440, 900, 'aviso'],
    ['cuadros', 'album', 1440, 900, 'scroll'],
    ['cuadros', 'album', 1280, 800, '-', 1.5],
  ],
  'casos-1': [['casos', 1]],
  'casos-2': [['casos', 2]],
  tableta: [
    ['cuadros', 'album', 820, 1180, 'tactil', 2],
    ['cuadros', 'album', 1180, 820, 'tactil', 2],
    ['casos', 'tactil'],
  ],
  siluetas: [['siluetas']],
};

// Sin PARTE se pasa todo.
const parte = process.env.PARTE;
if (parte && !PARTES[parte]) throw new Error(`no existe la parte ${parte}`);
await corre(
  parte ? PARTES[parte] : Object.values(PARTES).flat(),
  !parte || parte === 'siluetas' ? 'muchos fotos' : 'fotos',
);
