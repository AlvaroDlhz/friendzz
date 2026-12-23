// Quien lleva tiempo sin abrir friendzz salta de la versión de antes del motor
// a la nueva, sin pasar por la de main (ver `cortes-perfil.mjs`).
// anterior: sin-motor
// primero: tarda unos 20 minutos
process.env.PARTE = 'perfil';
await import('./cortes-perfil.mjs');
