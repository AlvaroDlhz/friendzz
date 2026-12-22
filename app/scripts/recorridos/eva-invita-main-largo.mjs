// La invitación de Eva, con mucho historial (ver `comun/volver.mjs`).
import { ANA, EVA, invitar } from './comun/volver.mjs';

await invitar({ nuevas: [ANA, EVA], muchos: 3000, veces: 3 });
