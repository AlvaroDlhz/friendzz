// La primera apertura tras actualizar, cerrando a medias la pestaña y el navegador, y reintentando con el motor parado.
// necesita: app/src/components/Updating.svelte
// repite: 3
// anterior: sin-motor
import { primeraApertura } from './comun/primera-apertura.mjs';

await primeraApertura({ MANY: 35_000, cierres: true });
