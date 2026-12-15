import { ACCESSORIES, createPlayer, supported } from "./player.js";
import { openStorage } from "./storage.js";

const status = document.getElementById("status");
const metrics = document.getElementById("metrics");

if (supported()) {
  start();
} else {
  status.textContent = "Serve this page with bin/serve: shared memory needs cross-origin isolation";
}

async function start() {
  const storage = await openStorage().catch(() => null);
  let game = null;
  const player = createPlayer({
    canvas: document.getElementById("screen"),
    accessory: ACCESSORIES.CONTROLLER_PAK,
    onStatus: (text) => {
      status.textContent = text === "Ready" ? "Choose a ROM" : text;
    },
    onStats: showStats,
    onSave: (bytes) => storage?.write(`${game}/save`, bytes),
    onPak: (bytes) => storage?.write("pak", bytes),
  });

  document.getElementById("accessory").addEventListener("change", (event) => {
    player.setAccessory(Number(event.target.value));
  });

  document.getElementById("rom").addEventListener("change", async (event) => {
    const file = event.target.files[0];
    if (!file) return;
    game = file.name;
    const save = (await storage?.read(`${game}/save`)) ?? null;
    const pak = (await storage?.read("pak")) ?? null;
    await player.load(await file.arrayBuffer(), { name: file.name, save, pak });
  });
}

function showStats(stats) {
  const rows = [
    ["Speed", `${(stats.speed * 100).toFixed(0)} %`, stats.speed < 0.98],
    ["Fields/s", stats.fieldsPerSecond.toFixed(1), false],
    ["Field time", `${stats.average.toFixed(1)} ms`, stats.average > stats.budget],
    ["Worst field", `${stats.worst.toFixed(1)} ms`, stats.worst > stats.budget],
    ["Budget", `${stats.budget.toFixed(1)} ms`, false],
    ["Frames/s", stats.framesPerSecond.toFixed(1), false],
    ["Audio buffer", `${stats.audio.toFixed(0)} ms`, stats.clock === "audio" && stats.audio < 20],
    ["Audio gaps/s", stats.gapsPerSecond.toFixed(0), stats.clock === "audio" && stats.gapsPerSecond > 0],
    ["Pacing", stats.clock, false],
    ["Resolution", `${stats.width}x${stats.height}`, false],
  ];
  metrics.replaceChildren(
    ...rows.flatMap(([label, value, warning]) => {
      const term = document.createElement("dt");
      term.textContent = label;
      const detail = document.createElement("dd");
      detail.textContent = value;
      detail.classList.toggle("warning", warning);
      return [term, detail];
    }),
  );
}
