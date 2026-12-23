// La primera apertura tras actualizar, con el motor atascado al bajar: «Reintentar» deja paso al avance.
// necesita: app/src/components/Updating.svelte
// anterior: sin-motor
import { primeraApertura } from './comun/primera-apertura.mjs';

await primeraApertura({ MANY: 8_000, relevo: true });
