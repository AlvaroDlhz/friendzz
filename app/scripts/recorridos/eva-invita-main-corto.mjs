// La invitación de Eva, con poco historial (ver `comun/volver.mjs`).
import { ANA, EVA, invitar } from './comun/volver.mjs';

await invitar({ nuevas: [ANA, EVA], muchos: 50, veces: 8 });
