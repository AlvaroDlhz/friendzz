// La invitación de Eva, con mucho historial (ver `comun/volver.mjs`).
import { ANA, BETO, invitar } from './comun/volver.mjs';

await invitar({ nuevas: [ANA, BETO], muchos: 3000, veces: 3 });
