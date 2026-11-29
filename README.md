<div align="center">
  <h1>Aletop</h1>
  <p>Monitor de sistema para Linux y Windows, escrito en Rust y con una interfaz de terminal inspirada en <strong>btop</strong>.</p>
  <p>
    <a href="LICENSE">Licencia Apache 2.0</a> ·
    <a href="CONTRIBUTING.md">Cómo contribuir</a>
  </p>
</div>

<p align="center">
  <img src="assets/linux.png" alt="Captura de Aletop en Linux" width="48%">
  <img src="assets/windows.png" alt="Captura de Aletop en Windows" width="48%">
</p>

<hr>

<h2>Funciones</h2>

<ul>
  <li><strong>Linux:</strong> uso de CPU y núcleos, memoria, discos, red, procesos, batería, temperaturas, ventiladores y consumo cuando el hardware expone esas lecturas.</li>
  <li><strong>Windows:</strong> primera versión de monitoreo con CPU e hilos lógicos, memoria, discos locales, procesos, tiempo encendido, batería y estadísticas de red.</li>
  <li>El proyecto también incluye el binario <code>fanctl</code> para controlar ventiladores HP compatibles con Linux. Aletop es solo de monitoreo y no cambia la configuración del equipo.</li>
</ul>

<h2>Requisitos</h2>

<ul>
  <li>Rust estable con edition 2024.</li>
  <li>Una terminal compatible con crossterm para la interfaz interactiva.</li>
  <li>Linux: sistema con <code>/proc</code> y <code>/sys</code> montados.</li>
  <li>Opcional en Linux: <code>nvidia-smi</code> para lecturas de GPU NVIDIA y <code>ip</code> para mostrar la dirección IPv4.</li>
</ul>

<h2>Compilar y ejecutar Aletop</h2>

<p>Desde la carpeta del proyecto:</p>

<pre><code>cargo build --release --bin aletop
cargo run --release --bin aletop</code></pre>

<p>El ejecutable queda en <code>target/release/aletop</code>. Presiona <code>q</code> o <code>Esc</code> para salir. Si la salida no es una terminal, Aletop imprime un resumen de las lecturas disponibles.</p>

<h3>Instalar en Linux</h3>

<p>Para instalar Aletop como comando del usuario:</p>

<pre><code>bash install-aletop.sh</code></pre>

<p>El instalador usa <code>cargo install</code> y coloca el comando en <code>~/.cargo/bin</code>. Si la terminal no encuentra <code>aletop</code>, agrega esa carpeta a tu <code>PATH</code> y abre una terminal nueva.</p>

<h2>Control de ventiladores en Linux</h2>

<p>En el panel puedes pulsar <code>AUTO</code>, <code>MAX</code>, ajustar RPM con <code>−</code>/<code>+</code> y aplicar hasta 6000 RPM. Los atajos son <code>F1</code> (AUTO), <code>F2</code> (MAX) y <code>F3</code> para escribir RPM y confirmar con <code>Enter</code>. La interfaz muestra un modal de progreso y captura de forma oculta la contraseña cuando <code>sudo</code> la solicita.</p>

<p>Para compilar la herramienta por separado:</p>

<pre><code>cargo build --release --bin fanctl</code></pre>

<p><code>fanctl</code> requiere una laptop HP compatible con Linux y el módulo <code>hp-wmi</code>. Para mostrar RPM exactas, el controlador debe exponer <code>fan1_target</code> y <code>fan2_target</code>.</p>

<pre><code>sudo ./target/release/fanctl status
sudo ./target/release/fanctl rpm 3000
sudo ./target/release/fanctl auto
sudo ./target/release/fanctl max</code></pre>

<p>Los cambios manuales pueden tardar varios segundos en reflejarse. Usa <code>auto</code> para devolver el control al firmware.</p>

<h2>Sensores y compatibilidad</h2>

<p>En Linux, los datos generales se leen de <code>/proc</code> y <code>/sys</code>. Las temperaturas y RPM se buscan entre los dispositivos hwmon disponibles, así que no dependen del número variable <code>hwmonN</code>. La disponibilidad y los nombres de sensores dependen del kernel, los controladores y el hardware; las lecturas ausentes se muestran como <code>N/A</code> o se omiten.</p>

<p>La lista de procesos se ordena por actividad de CPU desde la lectura anterior. En la primera actualización todavía no hay una lectura previa, por lo que su uso de CPU aparece en cero.</p>

<h2>Windows</h2>

<p>La versión para Windows usa PowerShell y clases CIM integradas para leer carga de CPU e hilos lógicos, memoria, discos locales, procesos, tiempo encendido, porcentaje de batería cuando Windows la expone y estadísticas de red. Si está disponible <code>nvidia-smi</code>, también muestra uso, memoria, temperatura y potencia de la GPU NVIDIA.</p>

<pre><code>cargo build --release --bin aletop
.\target\release\aletop.exe</code></pre>

<p>Las temperaturas dependen del hardware y sus controladores. Algunas métricas específicas de Linux y el uso de la GPU integrada pueden no estar disponibles. El control de ventiladores está deshabilitado en Windows mientras se investiga una interfaz compatible con cada modelo.</p>

<h2>Estado del proyecto</h2>

<p>Aletop es un monitor inspirado en btop, no un clon completo: todavía no incluye toda la configuración, navegación, filtros ni personalización de btop.</p>

<h2>Contribuir</h2>

<p>Consulta <a href="CONTRIBUTING.md">CONTRIBUTING.md</a> para preparar el proyecto, reportar problemas y enviar cambios.</p>

<h2>Licencia</h2>

<p>Este proyecto se distribuye bajo la licencia <a href="LICENSE">Apache License, Version 2.0</a>. Las dependencias de terceros conservan sus propias licencias.</p>
