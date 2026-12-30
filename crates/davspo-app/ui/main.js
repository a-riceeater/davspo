const { core: { invoke }, event: { listen } } = window.__TAURI__;
const $ = (id) => document.getElementById(id);
const sliders = {
  duckPercent: (v) => `${v}%`,
  resumeDelayMs: (v) => `${(v / 1000).toFixed(2)} s`,
  fadeMs: (v) => (v === 0 ? "Off" : `${(v / 1000).toFixed(2)} s`),
};
let settings;

function showProblem(text) {
  $("problem").textContent = text ?? "";
  $("problem").hidden = !text;
}

function showSettings(next) {
  settings = next;
  $("enabled").checked = settings.enabled;
  $("action").value = settings.action;
  $("duck-row").hidden = settings.action !== "duck";
  for (const [id, format] of Object.entries(sliders)) {
    $(id).value = settings[id];
    document.querySelector(`output[for=${id}]`).textContent = format(settings[id]);
  }
}

function showView(view) {
  if (!view) return;
  const { resolve, player, engine } = view;
  $("resolve").textContent = {
    notRunning: "Not running", stopped: "Connected, stopped", playing: "Timeline playing", unavailable: "Cannot read playback",
  }[resolve.state];
  $("player-name").textContent = player.name;
  const playback = player.running ? { playing: "Playing", paused: "Paused", stopped: "Stopped" }[player.playback] ?? "Unknown" : "Not running";
  $("playback").textContent = engine === "idle" ? playback : `${playback} (${engine})`;
  $("title").textContent = player.track?.title ?? "Nothing playing";
  $("artist").textContent = player.track?.artist ?? "";
  const playing = player.playback === "playing";
  $("toggle").textContent = playing ? "Pause" : "Play";
  $("toggle").dataset.action = playing ? "pause" : "play";
  for (const button of document.querySelectorAll("button")) button.disabled = !player.running;
  showProblem(player.error ? `${player.name}: ${player.error}` : resolve.detail ? `Resolve: ${resolve.detail}` : null);
}

function addLog(lines) {
  const log = $("log");
  const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 20;
  log.append(...lines.map((line) => `${line}\n`));
  while (log.childNodes.length > 300) log.firstChild.remove();
  if (atEnd) log.scrollTop = log.scrollHeight;
}

function change(patch) {
  showSettings({ ...settings, ...patch });
  invoke("save_settings", { settings }).catch(showProblem);
}

$("enabled").addEventListener("change", (e) => change({ enabled: e.target.checked }));
$("action").addEventListener("change", (e) => change({ action: e.target.value }));
for (const id of Object.keys(sliders)) $(id).addEventListener("input", (e) => change({ [id]: Number(e.target.value) }));
$("login").addEventListener("change", async (e) => {
  try {
    e.target.checked = await invoke("set_launch_at_login", { enabled: e.target.checked });
  } catch (error) {
    e.target.checked = !e.target.checked;
    showProblem(`Launch at login: ${error}`);
  }
});
for (const button of document.querySelectorAll("button")) {
  button.addEventListener("click", () => invoke("control", { action: button.dataset.action }).catch(showProblem));
}
document.querySelector("details").addEventListener("toggle", () => { $("log").scrollTop = $("log").scrollHeight; });

(async () => {
  await listen("view", (e) => showView(e.payload));
  await listen("settings", (e) => showSettings(e.payload));
  const everything = await invoke("load");
  showSettings(everything.settings);
  showView(everything.view);
  $("login").checked = everything.launchAtLogin;
  $("log-path").textContent = everything.logPath;
  addLog(everything.log);
  await listen("log", (e) => addLog([e.payload]));
})();
