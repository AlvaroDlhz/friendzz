// Si hubiera que volver a la versión anterior: perfiles llenos que ya usaron la
// nueva se abren otra vez en la de main, siguen escribiéndose y no pierden nada,
// tampoco al pasar de nuevo a la nueva.
// primero: es de los que más tardan
process.env.VUELTA = '1';
await import('./perfil.mjs');
