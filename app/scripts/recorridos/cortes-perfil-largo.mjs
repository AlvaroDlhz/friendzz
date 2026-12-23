// Quien vuelve a un servidor mientras a otro se le corta la página, muchas veces
// (ver `cortes-perfil.mjs`): hasta seis vueltas en cada una de ocho máquinas.
// Para antes de publicar un cambio del motor. Tarda unos 23 minutos.
// aparte: solo se pasa si se pide por su nombre
// partes: 1 2 3 4 5 6 7 8
// primero: es de los que más tardan
process.env.VUELTAS = '6';
await import('./cortes-perfil.mjs');
