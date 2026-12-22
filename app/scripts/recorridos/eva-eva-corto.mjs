// La invitación de Eva, con poco historial (ver `comun/volver.mjs`).
import { ANA, invitar } from './comun/volver.mjs';

await invitar({ nuevas: [ANA], muchos: 50, veces: 8 });
