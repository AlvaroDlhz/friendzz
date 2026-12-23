// La primera apertura tras actualizar: qué se ve mientras se convierten los datos.
// necesita: app/src/components/Updating.svelte
// anterior: sin-motor
import { primeraApertura } from './comun/primera-apertura.mjs';

await primeraApertura({ MANY: 8_000, cortes: false });
