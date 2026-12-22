// La invitación de Eva, con mucho historial (ver `comun/volver.mjs`).
import { ANA, BETO, EVA, invitar } from './comun/volver.mjs';

await invitar({ nuevas: [ANA, BETO, EVA], muchos: 3000, veces: 3 });
