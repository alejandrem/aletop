# Cómo contribuir

¡Gracias por ayudar con Aletop! Puedes contribuir reportando problemas, mejorando la documentación o enviando cambios de código.

## Antes de empezar

- Busca si ya existe una issue sobre el cambio o problema.
- Para una modificación grande, abre primero una issue y describe la propuesta.
- Incluye el sistema operativo, versión, modelo de equipo y pasos para reproducir los problemas de sensores. Oculta nombres de usuario, direcciones IP y otros datos personales en las capturas y registros.

## Preparar el proyecto

Necesitas Rust estable con soporte para edition 2024. Desde la carpeta del repositorio, puedes comprobar y compilar los binarios con:

```sh
cargo check --bins
cargo build --release --bin aletop
cargo build --release --bin fanctl
```

En Windows, el control de ventiladores todavía no está habilitado. La disponibilidad de temperaturas, GPU y otros sensores depende del equipo, los controladores y los permisos de Windows.

## Enviar cambios

- Mantén los cambios centrados en una sola tarea cuando sea posible.
- Ejecuta `cargo fmt --check` antes de enviar cambios de Rust.
- Describe qué cambiaste, por qué y cómo lo comprobaste.
- Para sensores, indica el equipo y la fuente del dato. No etiquetes una lectura ACPI como temperatura de CPU o GPU sin verificar su significado.
- No actives escritura de velocidad o modo de ventilador en equipos no verificados. El control de ventiladores puede afectar el enfriamiento y debe tener una forma de devolver el control al firmware.
- Si el cambio es específico de un sistema operativo, evita romper la compilación del otro.

## Reportar un problema

Abre una issue con un título concreto e incluye:

1. Sistema operativo y versión.
2. Modelo del equipo y hardware relevante.
3. Pasos para reproducir el problema.
4. Resultado esperado y resultado observado.
5. Mensajes de error o una captura, quitando datos personales.

Al compartir comandos o registros, revisa que no incluyan contraseñas, tokens ni información privada.

## Licencia de las contribuciones

Al enviar intencionalmente una contribución para incluirla en este proyecto, la envías bajo la licencia Apache 2.0, salvo que indiques explícitamente otro acuerdo. Consulta el archivo `LICENSE`.
