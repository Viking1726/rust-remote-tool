const remoteFiles = [
  { name: "releases", size: "folder" },
  { name: "shared", size: "folder" },
  { name: "nginx.conf", size: "12 KB" },
  { name: "app-2026-04-20.log", size: "4.8 MB" },
  { name: "backup.tar.gz", size: "84 MB" },
];

const terminalScreen = document.querySelector("#terminalScreen");
const terminalInput = document.querySelector("#terminalInput");
const sessionLabel = document.querySelector("#sessionLabel");
const fileTable = document.querySelector("#fileTable");
const queueList = document.querySelector("#queueList");
const dropZone = document.querySelector("#dropZone");

function appendTerminal(line, tone = "normal") {
  const row = document.createElement("p");
  row.innerHTML =
    tone === "command"
      ? `<span class="accent">remote</span>:~$ ${escapeHtml(line)}`
      : escapeHtml(line);
  terminalScreen.insertBefore(row, terminalScreen.lastElementChild);
  terminalScreen.scrollTop = terminalScreen.scrollHeight;
}

function escapeHtml(value) {
  return value.replace(/[&<>"']/g, (char) => {
    const entities = {
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
      "'": "&#039;",
    };
    return entities[char];
  });
}

function renderFiles() {
  fileTable.querySelectorAll(".file-row:not(.heading)").forEach((row) => row.remove());

  for (const file of remoteFiles) {
    const row = document.createElement("div");
    row.className = "file-row";
    row.innerHTML = `
      <span>${file.size === "folder" ? "▸" : "•"} ${escapeHtml(file.name)}</span>
      <span>${escapeHtml(file.size)}</span>
      <button type="button">Get</button>
    `;
    row.querySelector("button").addEventListener("click", () => {
      addTransfer(`Download ${file.name}`, "SFTP get");
      appendTerminal(`download /var/www/shared/${file.name} -> ~/Downloads/${file.name}`);
    });
    fileTable.appendChild(row);
  }
}

function addTransfer(title, label) {
  const item = document.createElement("div");
  item.className = "queue-item";
  item.innerHTML = `
    <strong>${escapeHtml(title)}</strong>
    <span>${escapeHtml(label)}</span>
    <div class="progress"><span style="--value: 8%"></span></div>
  `;
  queueList.prepend(item);

  const bar = item.querySelector(".progress span");
  let progress = 8;
  const timer = setInterval(() => {
    progress += Math.ceil(Math.random() * 18);
    bar.style.setProperty("--value", `${Math.min(progress, 100)}%`);
    if (progress >= 100) {
      clearInterval(timer);
      item.querySelector("span").textContent = "Done";
    }
  }, 260);
}

function uploadPaths(paths) {
  for (const path of paths) {
    const fileName = path.split(/[\\/]/).filter(Boolean).pop() || "dropped-file";
    addTransfer(`Upload ${fileName}`, "SFTP put");
    appendTerminal(`put ${path} /var/www/shared/uploads/${fileName}`);
  }
}

document.querySelector("#connectionForm").addEventListener("submit", (event) => {
  event.preventDefault();
  const host = document.querySelector("#host").value.trim();
  const user = document.querySelector("#user").value.trim();
  sessionLabel.textContent = `${user}@${host}`;
  appendTerminal(`Connected to ${user}@${host}`);
});

document.querySelector("#sendCommand").addEventListener("click", () => {
  const command = terminalInput.value.trim();
  if (!command) {
    return;
  }

  appendTerminal(command, "command");
  if (command.startsWith("/") || command.startsWith("~")) {
    uploadPaths([command]);
  } else {
    appendTerminal(`preview output for: ${command}`);
  }
  terminalInput.value = "";
});

terminalInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    document.querySelector("#sendCommand").click();
  }
});

dropZone.addEventListener("dragover", (event) => {
  event.preventDefault();
  dropZone.classList.add("dragging");
});

dropZone.addEventListener("dragleave", () => {
  dropZone.classList.remove("dragging");
});

dropZone.addEventListener("drop", (event) => {
  event.preventDefault();
  dropZone.classList.remove("dragging");
  const paths = [...event.dataTransfer.files].map((file) => file.name);
  uploadPaths(paths.length ? paths : ["dropped-file.bin"]);
});

document.querySelector("#simulateDrop").addEventListener("click", () => {
  uploadPaths(["/Users/viking/Desktop/release-notes.pdf"]);
});

document.querySelector("#refreshFiles").addEventListener("click", () => {
  appendTerminal("sftp readdir /var/www/shared");
  renderFiles();
});

document.querySelector("#pasteUpload").addEventListener("click", () => {
  const value = document.querySelector("#clipboardBox").value.trim();
  if (value) {
    uploadPaths([value]);
  }
});

renderFiles();
addTransfer("Idle connection keepalive", "Ready");
