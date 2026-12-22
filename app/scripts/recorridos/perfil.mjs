// Un perfil lleno, creado con la versión de main, se abre con la nueva sin
// perder nada. Es app/scripts/perfiles.mjs, con los mismos argumentos que los
// demás recorridos.
const [nueva, base, salida] = process.argv.slice(2);
process.argv.splice(2, 3, base, nueva, salida);
await import('../perfiles.mjs');
