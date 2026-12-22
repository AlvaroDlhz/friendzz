// La primera apertura tras actualizar, recargando cinco veces a medias.
// necesita: app/src/components/Updating.svelte
import { primeraApertura } from './comun/primera-apertura.mjs';

await primeraApertura({ MANY: 25_000, cortes: true });
