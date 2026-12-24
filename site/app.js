"use strict";

const $ = (id) => document.getElementById(id);
const SVG = "http://www.w3.org/2000/svg";

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function press(group, active) {
  for (const button of group) button.setAttribute("aria-pressed", String(button === active));
}

/** `text` peut être une fonction, lue au moment du clic. */
function copyButton(text) {
  const button = el("button", { type: "button", textContent: "Copier" });
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(typeof text === "function" ? text() : text);
      button.textContent = "Copié";
    } catch {
      button.textContent = "Copie refusée";
    }
    setTimeout(() => { button.textContent = "Copier"; }, 1500);
  });
  return button;
}

/** Sépare le nom de l'extension, « .tar.gz » compris. */
function splitName(name) {
  const match = name.match(/^(.+?)((?:\.tar)?\.[^.\s]+)$/);
  return match ? [match[1], match[2]] : [name, ""];
}

// --- Installation ---

function initInstall() {
  const show = (item, button) => {
    press(chips, button);
    $("in-steps").replaceChildren(...item.steps.map(([text, command]) => el("li", {},
      el("p", { textContent: text }),
      el("div", { className: "command" }, el("pre", { textContent: command }), copyButton(command)))));
  };
  const chips = INSTALLS.map((item) => {
    const button = el("button", { type: "button", textContent: item.name });
    button.addEventListener("click", () => show(item, button));
    return button;
  });
  $("in-cases").append(...chips);
  show(INSTALLS[0], chips[0]);
}

// --- Préférences ---

function initSettings() {
  const inputs = SETTINGS.map((setting) => {
    let input;
    if (setting.options) {
      input = el("select", {}, ...Object.entries(setting.options).map(([value, textContent]) => el("option", { value, textContent })));
    } else if (typeof setting.value === "boolean") {
      input = el("input", { type: "checkbox" });
    } else if (typeof setting.value === "number") {
      input = el("input", { type: "number", min: setting.min, max: setting.max });
    } else {
      input = el("input", { type: "text", autocomplete: "off", spellcheck: false });
    }
    $("pr-form").append(el("label", {}, el("span", { textContent: setting.label }), input));
    return input;
  });
  const read = (setting, input) => {
    if (typeof setting.value === "boolean") return input.checked;
    if (typeof setting.value !== "number") return input.value;
    const number = Math.trunc(Number(input.value));
    return input.value === "" ? setting.value : Math.min(setting.max, Math.max(setting.min, number));
  };
  const reset = () => SETTINGS.forEach((setting, i) => {
    if (typeof setting.value === "boolean") inputs[i].checked = setting.value;
    else inputs[i].value = setting.value;
  });
  // Une chaîne JSON sans caractère de contrôle est aussi une chaîne TOML valide.
  const file = () => SETTINGS
    .map((setting, i) => [setting, read(setting, inputs[i])])
    .filter(([setting, value]) => value !== setting.value)
    .map(([setting, value]) => `${setting.key} = ${JSON.stringify(value)}\n`)
    .join("");
  const draw = () => { $("pr-file").textContent = file() || "# Valeurs par défaut : aucun fichier n’est nécessaire.\n"; };
  $("pr-form").addEventListener("input", draw);
  $("pr-form").addEventListener("submit", (event) => event.preventDefault());
  $("pr-reset").addEventListener("click", () => { reset(); draw(); });
  $("pr-copy").replaceWith(copyButton(() => $("pr-file").textContent));
  reset();
  draw();
}

// --- Annulation ---

/** Mêmes étapes et mêmes inverses que crates/hdg-files-core/src/ops/mod.rs. */
function initSandbox() {
  let files, undo, redo, selected, nextId, message;
  const at = (folder, name) => files.find((f) => f.folder === folder && f.name === name);
  const place = (step) => `${FOLDERS[step.folder]}/${step.name}`;

  function reset() {
    nextId = 0;
    files = FILES.map((file) => ({ ...file, id: nextId++ }));
    undo = [];
    redo = [];
    selected = files.find((f) => f.name === "Rapport.odt").id;
    message = "Choisissez une action.";
  }

  function freeName(folder, name) {
    const [stem, extension] = splitName(name);
    let n = 2;
    while (at(folder, `${stem} (${n})${extension}`)) n += 1;
    return `${stem} (${n})${extension}`;
  }

  // Chaque fonction modifie l'état et rend l'étape à inscrire au journal.
  function create(source, folder, name) {
    const file = { ...source, id: nextId++, folder, name };
    files.push(file);
    return { type: "Create", id: file.id, folder, name };
  }
  function trash(file) {
    const step = { type: "Trash", id: file.id, folder: file.folder, name: file.name };
    file.folder = "trash";
    return step;
  }
  function move(file, folder, name) {
    const step = { type: "Move", id: file.id, from: { folder: file.folder, name: file.name }, to: { folder, name } };
    Object.assign(file, { folder, name });
    return step;
  }

  function revert(steps) {
    return [...steps].reverse().map((step) => {
      const file = files.find((f) => f.id === step.id);
      switch (step.type) {
        case "Create": return trash(file);
        case "Trash":
          Object.assign(file, { folder: step.folder, name: step.name });
          return { ...step, type: "Create" };
        default: return move(file, step.from.folder, step.from.name);
      }
    });
  }

  function commit(label, steps) {
    undo.push({ label, steps });
    redo = [];
    message = `${label}.`;
    const last = steps.at(-1);
    if (last) selected = last.id;
  }

  function transfer(file, mode) {
    const folder = file.folder === "docs" ? "save" : "docs";
    const verb = mode === "copy" ? "copié" : "déplacé";
    const run = (name, before) => {
      const steps = before ? [trash(before)] : [];
      steps.push(mode === "copy" ? create(file, folder, name) : move(file, folder, name));
      commit(`« ${file.name} » ${verb} vers ${FOLDERS[folder]}`, steps);
      draw();
    };
    const existing = at(folder, file.name);
    if (!existing) return run(file.name);
    const free = freeName(folder, file.name);
    const choice = (label, action) => {
      const button = el("button", { type: "button", textContent: label });
      button.addEventListener("click", action);
      return button;
    };
    draw(true);
    $("sb-panel").replaceChildren(
      el("h3", { textContent: `Remplacer « ${file.name} » ?` }),
      el("p", { textContent: `Existant : ${existing.note}. Nouveau : ${file.note}. L’ancien ira à la corbeille.` }),
      el("div", { className: "chips" },
        choice("Ignorer", () => { message = "Élément ignoré, rien n’a changé."; draw(); }),
        choice(`Garder les deux : ${free}`, () => run(free)),
        choice("Remplacer", () => run(file.name, existing))),
    );
    $("sb-panel").querySelector("button").focus();
  }

  function describe(step) {
    switch (step.type) {
      case "Create": return `Create ${place(step)}`;
      case "Trash": return `Trash ${place(step)}`;
      default: return `Move ${place(step.from)} → ${place(step.to)}`;
    }
  }

  function draw(asking = false) {
    $("sb-folders").replaceChildren(...Object.entries(FOLDERS).map(([folder, label]) => {
      const inside = files.filter((f) => f.folder === folder).sort((a, b) => a.name.localeCompare(b.name, "fr", { numeric: true }));
      const list = el("ul", {}, ...inside.map((file) => {
        const button = el("button", { type: "button", className: "file" }, file.name, el("small", { textContent: file.note }));
        button.setAttribute("aria-pressed", String(file.id === selected));
        button.addEventListener("click", () => { selected = file.id; message = "Choisissez une action."; draw(); });
        return el("li", {}, button);
      }));
      return el("div", { className: "folder" }, el("h3", { textContent: label }),
        inside.length ? list : el("p", { className: "empty", textContent: "Vide" }));
    }));

    const file = files.find((f) => f.id === selected);
    const usable = Boolean(file) && file.folder !== "trash" && !asking;
    for (const id of ["sb-copy", "sb-move", "sb-rename", "sb-trash"]) $(id).disabled = !usable;
    const other = file?.folder === "save" ? "Documents" : "Sauvegarde";
    $("sb-copy").textContent = `Copier vers ${other}`;
    $("sb-move").textContent = `Déplacer vers ${other}`;
    $("sb-undo").disabled = asking || !undo.length;
    $("sb-redo").disabled = asking || !redo.length;

    if (!asking) {
      $("sb-panel").replaceChildren(
        el("h3", { textContent: file ? `« ${file.name} » dans ${FOLDERS[file.folder]}` : "Aucune sélection" }),
        el("p", { textContent: message }),
      );
    }
    const line = (entry, undone) => el("li", { className: undone ? "undone" : "", textContent: entry.steps.map(describe).join(", puis ") });
    // Un journal annulé est stocké inversé : on réaffiche l'opération d'origine.
    const lines = [...undo.map((e) => line(e, false)), ...[...redo].reverse().map((e) => line({ steps: e.origin }, true))];
    $("sb-journal").replaceChildren(...(lines.length ? lines : [el("li", { className: "empty", textContent: "Aucune opération" })]));
  }

  const current = () => files.find((f) => f.id === selected);
  $("sb-copy").addEventListener("click", () => transfer(current(), "copy"));
  $("sb-move").addEventListener("click", () => transfer(current(), "move"));
  $("sb-rename").addEventListener("click", () => {
    const file = current(), [stem, extension] = splitName(file.name);
    const wanted = stem.endsWith(" final") ? `${stem.slice(0, -6)}${extension}` : `${stem} final${extension}`;
    const name = at(file.folder, wanted) ? freeName(file.folder, wanted) : wanted;
    commit(`« ${file.name} » renommé en « ${name} »`, [move(file, file.folder, name)]);
    draw();
  });
  $("sb-trash").addEventListener("click", () => {
    const file = current();
    commit(`« ${file.name} » mis à la corbeille`, [trash(file)]);
    draw();
  });
  $("sb-undo").addEventListener("click", () => {
    const entry = undo.pop();
    redo.push({ label: entry.label, origin: entry.steps, steps: revert(entry.steps) });
    message = `Annulé : ${entry.label}.`;
    draw();
  });
  $("sb-redo").addEventListener("click", () => {
    const entry = redo.pop();
    undo.push({ label: entry.label, steps: revert(entry.steps) });
    message = `Rétabli : ${entry.label}.`;
    draw();
  });
  $("sb-reset").addEventListener("click", () => { reset(); draw(); });
  reset();
  draw();
}

// --- Copie sûre ---

function initCopies() {
  let current = COPIES[0], step = 0;
  const chips = COPIES.map((item) => {
    const button = el("button", { type: "button", textContent: item.name });
    button.addEventListener("click", () => { current = item; step = 0; press(chips, button); draw(); });
    return button;
  });
  $("cp-cases").append(...chips);
  press(chips, chips[0]);
  $("cp-prev").addEventListener("click", () => { step -= 1; draw(); });
  $("cp-next").addEventListener("click", () => { step += 1; draw(); });

  function draw() {
    const steps = current.steps.map(({ name }, i) => {
      const button = el("button", { type: "button", textContent: name });
      button.setAttribute("aria-pressed", String(i === step));
      button.addEventListener("click", () => { step = i; draw(); $("cp-steps").children[i].firstChild.focus(); });
      return el("li", {}, button);
    });
    $("cp-steps").replaceChildren(...steps);
    const { name, text, cut, disk } = current.steps[step];
    $("cp-title").textContent = name;
    $("cp-text").textContent = text;
    $("cp-cut").textContent = cut;
    $("cp-disk").replaceChildren(...disk.map(([path, state, label]) =>
      el("tr", {}, el("td", {}, el("code", { textContent: path })), el("td", { className: state, textContent: label }))));
    $("cp-prev").disabled = step === 0;
    $("cp-next").disabled = step === current.steps.length - 1;
  }
  draw();
}

// --- Renommage par lot ---

/** Comme le moteur : une seule passe, un marqueur inconnu reste tel quel. */
function renamed(pattern, name, date, number) {
  const [stem, extension] = splitName(name);
  const values = {
    nom: stem, date,
    n: String(number), nn: String(number).padStart(2, "0"), nnn: String(number).padStart(3, "0"),
  };
  return pattern.replace(/\{(\w+)\}/g, (all, key) => values[key] ?? all) + extension;
}

function initRename() {
  const draw = () => {
    const start = Math.max(0, Math.trunc(Number($("rn-start").value)) || 0);
    const names = PHOTOS.map(([name, date], i) => renamed($("rn-pattern").value, name, date, start + i));
    const problem = (name) => {
      if (!splitName(name)[0].trim() || name.startsWith(".")) return "nom vide";
      if (name.includes("/")) return "caractère « / » interdit";
      return names.filter((n) => n === name).length > 1 ? "nom en double" : "";
    };
    const problems = names.map(problem);
    $("rn-names").replaceChildren(...PHOTOS.map(([name], i) => el("li", {},
      el("span", { textContent: name }), el("span", { textContent: "→" }),
      el("strong", { className: problems[i] ? "bad" : "", textContent: problems[i] ? `${names[i]} (${problems[i]})` : names[i] }))));
    $("rn-status").textContent = problems.some(Boolean)
      ? "L’application refuse de renommer tant qu’un nom pose problème."
      : "Le lot s’annule en une fois avec Ctrl+Z.";
  };
  $("rn-pattern").addEventListener("input", draw);
  $("rn-start").addEventListener("input", draw);
  draw();
}

// --- Architecture ---

function initArchitecture() {
  const svg = $("ar"), H = 54;
  const make = (tag, attrs, text) => {
    const node = document.createElementNS(SVG, tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
    if (text) node.textContent = text;
    return node;
  };

  for (const zone of ZONES) {
    svg.append(
      make("rect", { class: "zone-box", x: 10, y: zone.y, width: 700, height: zone.h, rx: 16 }),
      make("text", { class: "zone", x: 26, y: zone.y + 19 }, zone.label),
    );
  }

  const paths = LINKS.map(([from, to]) => {
    const a = NODES[from], b = NODES[to];
    const x1 = a.x + a.w / 2, x2 = b.x + b.w / 2;
    let d;
    if (a.y === b.y) {
      const [left, right] = a.x < b.x ? [a, b] : [b, a];
      const near = !Object.values(NODES).some((n) => n.y === a.y && n.x > left.x && n.x < right.x);
      // Un lien qui saute un voisin passe dessous.
      d = near
        ? `M${left.x + left.w} ${a.y + H / 2}H${right.x}`
        : `M${x1} ${a.y + H}v7H${x2}v-7`;
    } else {
      const y1 = a.y + H, y2 = b.y, mid = (y1 + y2) / 2;
      d = `M${x1} ${y1}C${x1} ${mid} ${x2} ${mid} ${x2} ${y2}`;
    }
    const path = make("path", { d });
    svg.append(path);
    return path;
  });

  const groups = {};
  for (const [id, node] of Object.entries(NODES)) {
    const group = make("g", { class: "node", tabindex: 0, role: "button", "aria-label": `${node.label}, ${node.sub}` });
    group.append(
      make("rect", { x: node.x, y: node.y, width: node.w, height: H, rx: 12 }),
      make("text", { x: node.x + node.w / 2, y: node.y + 24 }, node.label),
      make("text", { class: "sub", x: node.x + node.w / 2, y: node.y + 41 }, node.sub),
    );
    group.addEventListener("click", () => select(id));
    group.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") { event.preventDefault(); select(id); }
    });
    svg.append(group);
    groups[id] = group;
  }

  function select(id) {
    const linked = new Set();
    LINKS.forEach(([from, to], i) => {
      const on = from === id || to === id;
      paths[i].classList.toggle("on", on);
      if (on) linked.add(from === id ? to : from);
    });
    for (const [key, group] of Object.entries(groups)) {
      group.classList.toggle("on", key === id);
      group.classList.toggle("linked", linked.has(key));
      group.setAttribute("aria-pressed", String(key === id));
    }
    const node = NODES[id];
    const row = (term, value) => el("div", {}, el("dt", { textContent: term }), el("dd", { textContent: value }));
    $("ar-panel").replaceChildren(
      el("h3", { textContent: node.label }),
      el("p", { textContent: node.text }),
      el("dl", {},
        row("Échange avec", [...linked].map((key) => NODES[key].label).join(", ")),
        row("Code", node.src)),
    );
  }
  select("ops");
}

// --- Raccourcis et commandes ---

function initCommands() {
  const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const rows = COMMANDS.map(([command, text, copy]) => ({
    key: plain(`${command} ${text}`),
    row: el("li", {}, el(copy ? "code" : "kbd", { textContent: command }), el("span", { textContent: text }), copy ? copyButton(command) : ""),
  }));
  $("cm-list").append(...rows.map(({ row }) => row));
  const filter = $("cm-filter");
  const apply = () => {
    const words = plain(filter.value).split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const { key, row } of rows) {
      row.hidden = !words.every((word) => key.includes(word));
      shown += row.hidden ? 0 : 1;
    }
    $("cm-status").textContent = shown ? `${shown} sur ${rows.length}` : "Aucun résultat.";
  };
  filter.addEventListener("input", apply);
  apply();
}

initInstall();
initSettings();
initSandbox();
initCopies();
initRename();
initArchitecture();
initCommands();
