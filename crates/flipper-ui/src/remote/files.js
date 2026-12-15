(() => {
  "use strict";
  flipperTabs();
  const $ = (id) => document.getElementById(id);
  let locations = [],
    root = "",
    path = "",
    entries = [],
    selected = null,
    loading = false,
    available = false,
    busy = false,
    xhr = null,
    cancelled = false,
    action = "",
    listing = 0;
  let messageTimer = null;
  let dialogTarget = null;
  let replacementDecision = null;
  let uploadCheck = null;
  const destination = {
    root: "", path: "", entries: [], loading: false, available: false, generation: 0,
  };
  function scheduleMessage() {
    clearTimeout(messageTimer);
    const box = $("message");
    if (box.hidden || box.matches(":hover") || box.contains(document.activeElement)) return;
    messageTimer = setTimeout(() => { box.hidden = true; }, box.classList.contains("error") ? 8000 : 4000);
  }
  function message(text, error = false) {
    clearTimeout(messageTimer);
    $("message-text").textContent = text;
    $("message").className = error ? "error" : "";
    $("message").hidden = !text;
    scheduleMessage();
  }
  $("message-dismiss").onclick = () => message("");
  for (const event of ["mouseenter", "focusin"])
    $("message").addEventListener(event, () => clearTimeout(messageTimer));
  $("message").addEventListener("mouseleave", scheduleMessage);
  $("message").addEventListener("focusout", () => setTimeout(scheduleMessage, 0));
  function size(bytes) {
    if (bytes < 1024) return bytes + " B";
    const n = Math.min(3, Math.floor(Math.log(bytes) / Math.log(1024)));
    return (
      (bytes / 1024 ** n).toFixed(1) + " " + ["B", "KiB", "MiB", "GiB"][n]
    );
  }
  function url(endpoint, extra = {}, where = { root, path }) {
    return (
      "/files/" + endpoint + "?" + new URLSearchParams({ ...where, ...extra })
    );
  }
  async function request(endpoint, extra = {}, method = "GET", where, signal) {
    const response = await fetch(url(endpoint, extra, where), {
      method,
      headers: method === "POST" ? { "X-Flipctl-Files": "1" } : {},
      cache: "no-store", signal,
    });
    let result;
    try {
      result = await response.json();
    } catch {
      throw Error("One returned an invalid response. Refresh and try again.");
    }
    if (!response.ok) throw Error(result.error || "Operation failed");
    return result;
  }
  const actions = {
    open: () => navigate(root, [path, selected].filter(Boolean).join("/")),
    upload: () => $("picker").click(),
    download,
    mkdir: () => showDialog("mkdir"),
    copy: () => showDialog("copy"),
    rename: () => showDialog("rename"),
    delete: () => showDialog("delete"),
    refresh,
  };
  function actionEnabled(kind) {
    if (busy || loading) return false;
    if (kind === "refresh") return true;
    if (!root || !available) return false;
    if (kind === "upload" || kind === "mkdir") return true;
    const item = entries.find((entry) => entry.name === selected);
    if (!item || item.kind === "unsupported" || item.active) return false;
    if (item.temporary) return kind === "delete";
    if (kind === "open") return item.kind === "directory";
    if (kind === "download") return item.kind === "file";
    if (kind === "copy") return item.kind === "file" || item.kind === "directory";
    return kind === "rename" || kind === "delete";
  }
  function runAction(kind) {
    if (!actionEnabled(kind)) return;
    closeMenu(true);
    actions[kind]();
  }
  function controls() {
    const item = entries.find((e) => e.name === selected);
    $("selected").textContent = item ? item.name : "Select a file or folder";
    for (const button of document.querySelectorAll("[data-action]"))
      button.disabled = !actionEnabled(button.dataset.action);
    $("up").disabled = busy || loading || !path;
    if (busy || loading) closeMenu();
    for (const b of $("locations").children) b.disabled = busy;
    for (const row of $("entries").children)
      row.querySelector('input[type="checkbox"]').disabled = busy || loading || row.dataset.kind === "unsupported" || row.dataset.active === "true";
    updateDropHint();
  }
  function render() {
    closeMenu();
    const shown = entries.filter(
      (e) => e.temporary || $("hidden").checked || !e.name.startsWith("."),
    );
    if (!shown.some((entry) => entry.name === selected)) selected = null;
    $("entries").replaceChildren();
    for (const entry of shown) {
      const row = document.createElement("tr");
      row.dataset.name = entry.name;
      row.dataset.kind = entry.kind;
      row.dataset.active = String(entry.active);
      row.oncontextmenu = (event) => showMenu(event, entry);
      row.onkeydown = (event) => {
        if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10"))
          showMenu(event, entry);
      };
      row.setAttribute("aria-selected", String(selected === entry.name));
      const cell = document.createElement("td"),
        button = document.createElement("button");
      button.className = "filename";
      const icon = document.createElement("span");
      icon.className = "icon";
      icon.setAttribute("aria-hidden", "true");
      icon.textContent =
        entry.kind === "directory" ? "▰" : entry.kind === "file" ? "▤" : "↗";
      const label = document.createElement("span");
      label.textContent = entry.name;
      button.append(icon, label);
      if (entry.temporary) {
        const note = document.createElement("small");
        note.className = "transfer-note";
        note.textContent = entry.active ? "Transfer in progress" : "Incomplete transfer · can be deleted";
        label.append(note);
      }
      button.title = entry.temporary
        ? entry.active ? "Transfer in progress" : "Select incomplete transfer for deletion"
        : entry.kind === "directory"
          ? "Open folder"
          : entry.kind === "unsupported"
            ? "Links and special files cannot be opened"
            : "Select file";
      button.onclick = (event) => {
        event.stopPropagation();
        if (busy || loading) return;
        if (entry.kind === "directory" && !entry.temporary)
          navigate(root, [path, entry.name].filter(Boolean).join("/"));
        else {
          selected = entry.name;
          render();
        }
      };
      const selector = document.createElement("input");
      selector.type = "checkbox";
      selector.checked = selected === entry.name;
      selector.disabled = busy || loading || entry.kind === "unsupported" || entry.active;
      selector.setAttribute("aria-label", "Select " + entry.name);
      selector.onclick = (event) => {
        event.stopPropagation();
        selected = selector.checked ? entry.name : null;
        render();
      };
      const nameCell = document.createElement("div");
      nameCell.className = "name-cell";
      nameCell.append(selector, button);
      cell.append(nameCell);
      row.append(cell);
      const bytes = document.createElement("td");
      bytes.className = "meta";
      bytes.textContent =
        entry.kind === "file"
          ? size(entry.size)
          : entry.kind === "directory"
            ? "Folder"
            : "Unsupported";
      const date = document.createElement("td");
      date.className = "meta modified";
      date.textContent = entry.modified
        ? new Date(entry.modified * 1000).toLocaleString()
        : "—";
      row.append(bytes, date);
      row.onclick = () => {
        if (!busy && !loading) {
          selected = entry.name;
          render();
        }
      };
      $("entries").append(row);
    }
    $("empty").hidden = shown.length > 0;
    $("empty").textContent = entries.length
      ? "No visible files"
      : "This folder is empty. Drop files here to upload.";
    $("count").textContent = shown.length + " items";
    const label = locations.find((x) => x.id === root)?.label || "";
    $("path").textContent = label + (path ? " / " + path : "");
    for (const b of $("locations").children)
      b.setAttribute("aria-current", String(b.dataset.root === root));
    controls();
  }
  async function navigate(nextRoot, nextPath) {
    if (busy) return;
    const generation = ++listing;
    loading = true;
    available = false;
    selected = null;
    controls();
    $("empty").hidden = false;
    $("empty").textContent = "Loading…";
    $("entries").replaceChildren();
    $("listing-note").hidden = true;
    try {
      const result = await request("list", {}, "GET", {
        root: nextRoot,
        path: nextPath,
      });
      if (generation !== listing) return;
      root = nextRoot;
      path = nextPath;
      entries = result.entries;
      listingNotice("listing-note", result);
      available = true;
      render();
    } catch (error) {
      if (generation !== listing) return;
      entries = [];
      $("empty").textContent =
        "Folder unavailable. Refresh locations or choose another folder.";
      message(error.message, true);
    } finally {
      if (generation === listing) {
        loading = false;
        controls();
      }
    }
  }
  async function refresh() {
    if (busy) return;
    message("");
    try {
      const data = await request("roots");
      locations = data.roots;
      $("locations").replaceChildren();
      for (const location of locations) {
        const button = document.createElement("button");
        button.textContent = location.label;
        button.dataset.root = location.id;
        button.onclick = () => navigate(location.id, "");
        $("locations").append(button);
      }
      if (!locations.some((l) => l.id === root)) {
        root = locations[0]?.id || "";
        path = "";
      }
      if (root) await navigate(root, path);
      else {
        entries = [];
        root = "";
        path = "";
        render();
        $("empty").textContent = "No storage locations available.";
      }
    } catch (error) {
      message("Cannot reach One. " + error.message, true);
    }
  }
  function listingNotice(id, result) {
    $(id).hidden = !result.truncated;
    $(id).textContent = result.truncated
      ? "Showing only the first " + result.limit.toLocaleString() + " entries. Some items are not shown."
      : "";
  }
  function displayPath(where) {
    const label = locations.find((location) => location.id === where.root)?.label || "Storage";
    return label + (where.path ? " / " + where.path : "");
  }
  function dialogError(text) {
    $("dialog-error").textContent = text;
    $("dialog-error").hidden = !text;
  }
  function copyControls() {
    const name = $("name").value;
    const collision = destination.available && destination.entries.some((entry) => entry.name === name);
    const sameFile = dialogTarget?.root === destination.root &&
      dialogTarget?.path === destination.path && dialogTarget?.name === name;
    const sourcePath = [dialogTarget?.path, dialogTarget?.name].filter(Boolean).join("/");
    const insideSource = dialogTarget?.kind === "directory" && dialogTarget.root === destination.root &&
      (destination.path === sourcePath || destination.path.startsWith(sourcePath + "/"));
    $("copy-warning").textContent = insideSource
      ? "Choose a destination outside the folder being copied."
      : collision ? sameFile
        ? "This is the source folder. Choose another folder or a different name."
        : "That name already exists here. Choose another folder or a different name."
      : "";
    $("copy-warning").hidden = !collision && !insideSource;
    $("copy-target").textContent = "Copy into: " + displayPath(destination);
    $("confirm").disabled = busy || destination.loading || !destination.available || !name || collision || insideSource;
    $("confirm").textContent = busy ? "Copying…" : "Copy here";
    $("dest-root").disabled = $("name").disabled = $("dismiss").disabled = busy;
    $("dest-hidden").disabled = busy || destination.loading;
    for (const button of $("copy-browser").querySelectorAll("button"))
      button.disabled = busy || destination.loading;
    $("dest-up").disabled = busy || destination.loading || !destination.path;
    for (const button of $("dest-breadcrumbs").children)
      if (button.dataset.path === destination.path) button.disabled = true;
    $("copy-progress").hidden = !busy;
    $("copy-browser").hidden = $("name-label").hidden = $("copy-note").hidden = busy;
    $("form").setAttribute("aria-busy", String(busy));
  }
  function renderDestinationPath() {
    $("dest-breadcrumbs").replaceChildren();
    const segments = destination.path ? destination.path.split("/") : [];
    const label = locations.find((location) => location.id === destination.root)?.label || "Storage";
    for (let index = 0; index <= segments.length; index++) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = index ? segments[index - 1] : label;
      button.dataset.path = segments.slice(0, index).join("/");
      if (index === segments.length) button.setAttribute("aria-current", "location");
      button.onclick = () => browseDestination(destination.root, button.dataset.path);
      $("dest-breadcrumbs").append(button);
    }
  }
  function renderDestinationFolders() {
    $("dest-folders").replaceChildren();
    const folders = destination.entries.filter((entry) => entry.kind === "directory" && !entry.temporary &&
      ($("dest-hidden").checked || !entry.name.startsWith(".")));
    for (const entry of folders) {
      const button = document.createElement("button");
      button.type = "button";
      const icon = document.createElement("span");
      icon.className = "icon";
      icon.setAttribute("aria-hidden", "true");
      icon.textContent = "▰";
      const label = document.createElement("span");
      label.textContent = entry.name;
      button.append(icon, label);
      button.onclick = () => browseDestination(destination.root, [destination.path, entry.name].filter(Boolean).join("/"));
      $("dest-folders").append(button);
    }
    $("dest-empty").hidden = folders.length > 0;
    $("dest-empty").textContent = "No subfolders. You can copy into this folder.";
    copyControls();
  }
  async function browseDestination(nextRoot, nextPath, clearError = true) {
    if (busy) return;
    const generation = ++destination.generation;
    Object.assign(destination, { root: nextRoot, path: nextPath, entries: [], loading: true, available: false });
    if (clearError) dialogError("");
    $("dest-root").value = nextRoot;
    renderDestinationPath();
    $("dest-folders").replaceChildren();
    $("dest-empty").hidden = false;
    $("dest-empty").textContent = "Loading folders…";
    $("dest-listing-note").hidden = true;
    copyControls();
    try {
      const result = await request("list", {}, "GET", { root: nextRoot, path: nextPath });
      if (generation !== destination.generation || !$("dialog").open || action !== "copy") return;
      destination.entries = result.entries;
      listingNotice("dest-listing-note", result);
      destination.available = true;
      renderDestinationFolders();
    } catch (error) {
      if (generation !== destination.generation || !$("dialog").open || action !== "copy") return;
      $("dest-empty").textContent = "Folder unavailable. Go up or choose another location.";
      if (clearError) dialogError(error.message);
    } finally {
      if (generation === destination.generation && $("dialog").open && action === "copy") {
        destination.loading = false;
        copyControls();
      }
    }
  }
  function showDialog(kind) {
    message("");
    dialogError("");
    action = kind;
    $("dismiss").textContent = "Cancel";
    dialogTarget = { root, path, name: selected, kind: entries.find((entry) => entry.name === selected)?.kind };
    $("dialog").dataset.action = kind;
    $("dialog-title").textContent = {
      mkdir: "New folder", rename: "Rename", copy: "Copy file", delete: "Delete",
    }[kind];
    $("dialog-info").textContent = kind === "delete"
      ? "Delete “" + selected + "”" + (dialogTarget.kind === "directory" ? " and all files and folders inside it" : "") +
        " permanently? This cannot be undone. Location: " + displayPath(dialogTarget)
      : kind === "copy" ? "From: " + displayPath(dialogTarget) + " / " + selected : "";
    $("name-label").hidden = kind === "delete";
    $("name").required = kind !== "delete";
    $("name").disabled = $("dismiss").disabled = $("confirm").disabled = false;
    $("name").value = kind === "mkdir" ? "" : selected || "";
    $("copy-browser").hidden = $("copy-target").hidden = $("copy-note").hidden = kind !== "copy";
    $("copy-warning").hidden = $("copy-progress").hidden = true;
    $("form").setAttribute("aria-busy", "false");
    $("confirm").textContent = kind === "delete" ? "Delete" : kind === "copy" ? "Copy here" : "Save";
    if (kind === "copy") {
      const directory = dialogTarget.kind === "directory";
      $("dialog-title").textContent = directory ? "Copy folder" : "Copy file";
      $("copy-note").textContent = directory
        ? "Includes all nested files, hidden items and empty folders. Existing items are never replaced."
        : "Existing files are never replaced.";
      $("copy-progress-text").textContent = directory ? "Copying folder and its contents on One…" : "Copying file on One…";
    }
    if (kind === "delete" && dialogTarget.kind === "directory") {
      $("dialog-title").textContent = "Delete folder and contents?";
      $("confirm").textContent = "Delete folder";
    }
    $("dialog").showModal();
    updateDropHint();
    if (kind === "copy") {
      $("dest-root").replaceChildren();
      for (const location of locations) {
        const option = document.createElement("option");
        option.value = location.id;
        option.textContent = location.label;
        $("dest-root").append(option);
      }
      $("dest-hidden").checked = $("hidden").checked;
      browseDestination(root, path);
      $("dest-root").focus();
    } else if (kind !== "delete") {
      $("name").focus();
      $("name").select();
    } else {
      $("dismiss").focus();
    }
  }
  let progressStarted = 0, progressLastUpdate = 0, progressTimer = null, progressStatus = null;
  let progressOperation = "copy";
  function updateOperationTime() {
    const elapsed = Math.max(0, performance.now() - progressStarted);
    const deleting = progressOperation === "delete";
    const amount = deleting ? (progressStatus?.files || 0) + (progressStatus?.folders || 0) : progressStatus?.bytes || 0;
    const speed = elapsed ? Math.round(amount * 1000 / elapsed) : 0;
    const idle = Math.floor((performance.now() - progressLastUpdate) / 1000);
    $("copy-timing").textContent = Math.floor(elapsed / 1000) + " s elapsed · Average " +
      (deleting ? speed + " items/s" : size(speed) + "/s") +
      (idle >= 3 ? " · Last update " + idle + " s ago" : "");
  }
  function renderOperationProgress(status) {
    progressStatus = status;
    progressLastUpdate = performance.now();
    const deleting = progressOperation === "delete";
    const phase = {
      preparing: deleting ? "Checking and counting contents…" : "Counting files and folders…",
      copying: "Copying…", deleting: "Deleting…",
      saving: deleting ? "Saving deletion changes…" : status.current_kind === "folder" ? "Saving folder to storage…" : "Saving file to storage…",
      publishing: "Finishing copy…", cleaning: "Removing incomplete copy…",
    }[status.phase] || "Copying…";
    if ($("copy-progress-text").textContent !== phase) $("copy-progress-text").textContent = phase;
    const current = status.current_file || dialogTarget?.name || "";
    if ($("copy-current-file").textContent !== current) {
      $("copy-current-file").textContent = current;
      $("copy-current-file").title = current;
      $("copy-current-file").scrollTop = $("copy-current-file").scrollHeight;
    }
    $("copy-current-label").textContent = status.current_kind === "folder" ? "Current folder" : "Current file";
    $("copy-file-bytes").hidden = deleting;
    $("copy-file-bytes").textContent = !deleting && status.current_kind === "file" && status.phase !== "preparing"
      ? size(status.file_bytes || 0) + " / " + size(status.file_total || 0) : "";
    const meter = $("copy-meter");
    if (status.phase === "preparing" || status.phase === "cleaning") {
      meter.removeAttribute("value");
      $("copy-percent").textContent = "";
    } else {
      const totalItems = (status.total_files || 0) + (status.total_folders || 0);
      const ratio = deleting ? (totalItems ? ((status.files || 0) + (status.folders || 0)) / totalItems : 0)
        : status.total_bytes ? status.bytes / status.total_bytes
        : status.total_files ? status.files / status.total_files
          : status.total_folders ? status.folders / status.total_folders : 0;
      const percent = Math.max(0, Math.min(99, Math.floor(ratio * 100)));
      meter.value = percent;
      $("copy-percent").textContent = percent + "%";
    }
    $("copy-overall").textContent = status.phase === "preparing"
      ? "Found " + (status.total_files || 0) + " files · " + (status.total_folders || 0) + " folders" +
        (deleting ? "" : " · " + size(status.total_bytes || 0))
      : (deleting ? "Deleted " : "") + (status.files || 0) + " / " + (status.total_files || 0) + " files · " +
        (status.folders || 0) + " / " + (status.total_folders || 0) + " folders" +
        (deleting ? "" : " · " + size(status.bytes || 0) + " / " + size(status.total_bytes || 0));
    updateOperationTime();
  }
  function startOperationProgress(operation, target) {
    progressOperation = operation;
    progressStarted = performance.now();
    $("copy-progress").setAttribute("aria-label", operation === "delete" ? "Delete progress" : "Copy progress");
    $("copy-meter").setAttribute("aria-label", operation === "delete" ? "Overall deletion progress" : "Overall copy progress");
    renderOperationProgress({ phase: "preparing", current_file: target.name, current_kind: target.kind === "directory" ? "folder" : "file" });
    progressTimer = setInterval(updateOperationTime, 500);
    $("copy-progress").hidden = false;
  }
  function stopOperationProgress() {
    clearInterval(progressTimer);
    progressTimer = null;
    $("copy-progress").hidden = true;
  }
  async function progressRequest(operation, parameters, where) {
    const title = operation === "delete" ? "Deletion" : "Copy";
    let response;
    try {
      response = await fetch(url(operation, { ...parameters, progress: "1" }, where), {
        method: "POST", headers: { "X-Flipctl-Files": "1" }, cache: "no-store",
      });
    } catch { throw Error("Cannot reach One. Refresh the folder before retrying the operation."); }
    if (!response.ok || !response.headers.get("Content-Type")?.includes("application/x-ndjson")) {
      const result = await response.json();
      if (!response.ok || !result.ok) throw Error(result.error || title + " failed");
      return result;
    }
    const reader = response.body.getReader(), decoder = new TextDecoder();
    let buffered = "", result = null, failure = "";
    function event(line) {
      if (!line.trim()) return;
      const value = JSON.parse(line);
      if (value.type === "progress") renderOperationProgress(value);
      else if (value.type === "done") result = value.result;
      else if (value.type === "error") failure = value.error || title + " failed";
      else throw Error("Invalid operation status");
    }
    try {
      for (;;) {
        const { value, done } = await reader.read();
        buffered += decoder.decode(value, { stream: !done });
        let newline;
        while ((newline = buffered.indexOf("\n")) !== -1) {
          event(buffered.slice(0, newline));
          buffered = buffered.slice(newline + 1);
        }
        if (buffered.length > 128 * 1024) throw Error("Invalid operation status");
        if (done) { if (buffered.trim()) event(buffered); break; }
      }
    } catch {
      await reader.cancel().catch(() => {});
      if (!failure && !result) failure = operation === "delete"
        ? "Deletion status was interrupted. The confirmed deletion may still be running. Refresh the folder before retrying."
        : "Copy status was interrupted. Refresh the destination before retrying; the copy may have completed.";
    } finally { reader.releaseLock(); }
    if (failure) throw Error(failure);
    if (!result?.ok) throw Error(title + " status ended before completion. Refresh the folder before retrying.");
    return result;
  }
  async function deleteItem() {
    if (busy) return;
    const target = { ...dialogTarget }, directory = target.kind === "directory";
    let deleted = false;
    busy = true;
    controls();
    dialogError("");
    const originalTitle = $("dialog-title").textContent;
    const originalInfo = $("dialog-info").textContent;
    $("dialog-title").textContent = directory ? "Deleting folder…" : "Deleting file…";
    $("dialog-info").textContent = displayPath(target) + " / " + target.name;
    startOperationProgress("delete", target);
    $("confirm").disabled = $("dismiss").disabled = true;
    $("confirm").textContent = "Deleting…";
    $("form").setAttribute("aria-busy", "true");
    try {
      await progressRequest("delete", { name: target.name, ...(directory ? { recursive: "1" } : {}) }, { root: target.root, path: target.path });
      deleted = true;
    } catch (error) { dialogError(error.message); }
    finally {
      busy = false;
      controls();
      stopOperationProgress();
      $("dialog-title").textContent = originalTitle;
      $("dialog-info").textContent = originalInfo;
      $("confirm").disabled = $("dismiss").disabled = false;
      $("confirm").textContent = directory ? "Delete folder" : "Delete";
      $("form").setAttribute("aria-busy", "false");
    }
    if (deleted) {
      $("dialog").close();
      message(directory ? "Folder and its contents deleted." : "Deleted.");
      await navigate(target.root, target.path);
    }
  }

  async function copyItem() {
    copyControls();
    if ($("confirm").disabled) return;
    const source = { ...dialogTarget };
    const target = { root: destination.root, path: destination.path };
    const newName = $("name").value;
    let copied = false;
    busy = true;
    dialogError("");
    startOperationProgress("copy", source);
    controls();
    copyControls();
    try {
      await progressRequest("copy", {
        name: source.name, new_name: newName, dest_root: target.root, dest_path: target.path,
      }, { root: source.root, path: source.path });
      copied = true;
    } catch (error) {
      dialogError(error.message);
    } finally {
      stopOperationProgress();
      busy = false;
      controls();
      copyControls();
    }
    if (copied) {
      $("dialog").close();
      message("Copied “" + newName + "” to " + displayPath(target) + ".");
      await navigate(source.root, source.path);
    } else {
      await browseDestination(target.root, target.path, false);
    }
  }
  $("dest-root").onchange = () => browseDestination($("dest-root").value, "");
  $("dest-up").onclick = () => browseDestination(destination.root, destination.path.split("/").slice(0, -1).join("/"));
  $("dest-hidden").onchange = renderDestinationFolders;
  $("name").oninput = () => {
    if (action === "copy") { dialogError(""); copyControls(); }
  };
  $("dialog").addEventListener("close", () => {
    destination.generation++;
    if (!$("dialog").open) finishReplacement(false);
  });
  $("dialog").addEventListener("cancel", (event) => {
    if (replacementDecision) { event.preventDefault(); finishReplacement(false); }
    else if (busy) event.preventDefault();
  });
  $("form").onsubmit = async (event) => {
    event.preventDefault();
    if (action === "upload-replace") { finishReplacement(true); return; }
    if (action === "copy") { await copyItem(); return; }
    if (action === "delete") { await deleteItem(); return; }
    const kind = action, target = { ...dialogTarget }, newName = $("name").value;
    $("dialog").close();
    busy = true;
    controls();
    message("");
    try {
      await request(kind,
        kind === "mkdir" ? { name: newName }
          : { name: target.name, new_name: newName },
        "POST", { root: target.root, path: target.path });
      message(kind === "mkdir" ? "Folder created." : "Renamed.");
    } catch (error) {
      message(error.message, true);
    } finally {
      busy = false;
      await navigate(target.root, target.path);
    }
  };
  $("dismiss").onclick = () => {
    if (replacementDecision) finishReplacement(false);
    else if (!busy) $("dialog").close();
  };
  function finishReplacement(replace) {
    if (!replacementDecision) return;
    const resolve = replacementDecision;
    replacementDecision = null;
    if ($("dialog").open) $("dialog").close();
    resolve(replace);
  }
  function confirmReplacement(file, where, existing) {
    return new Promise((resolve) => {
      replacementDecision = resolve;
      action = "upload-replace";
      $("dialog").dataset.action = action;
      $("dialog-title").textContent = "Replace existing file?";
      $("dialog-info").textContent = "“" + file.name + "” already exists in " + displayPath(where) +
        ". Replace it with the file you are uploading? Existing: " + size(existing.size) +
        ". New: " + size(file.size) + ". This cannot be undone.";
      for (const id of ["name-label", "copy-browser", "copy-target", "copy-note", "copy-warning", "copy-progress", "dialog-error"])
        $(id).hidden = true;
      $("name").required = false;
      $("name").disabled = true;
      $("form").setAttribute("aria-busy", "false");
      $("dismiss").textContent = "Cancel upload";
      $("confirm").textContent = "Replace";
      $("dismiss").disabled = $("confirm").disabled = false;
      $("transfer-status").textContent = "Waiting for replacement confirmation";
      $("dialog").showModal();
      $("dismiss").focus();
    });
  }
  function uploadOne(file, where, index, total, version) {
    return new Promise((resolve, reject) => {
      xhr = new XMLHttpRequest();
      xhr.open("POST", url("upload", { name: file.name, ...(version ? { replace: version } : {}) }, where));
      xhr.setRequestHeader("X-Flipctl-Files", "1");
      xhr.timeout = 0;
      $("transfer-name").textContent = "Uploading " + file.name;
      $("transfer-status").textContent = index + 1 + " of " + total;
      $("progress").value = 0;
      xhr.upload.onprogress = (event) => {
        if (event.lengthComputable) {
          $("progress").value = (event.loaded / event.total) * 100;
          $("transfer-status").textContent =
            index +
            1 +
            " of " +
            total +
            " · " +
            size(event.loaded) +
            " / " +
            size(event.total) +
            (event.loaded === event.total ? " · Saving on One…" : "");
        }
      };
      xhr.onload = () => {
        let data;
        try {
          data = JSON.parse(xhr.responseText);
        } catch {
          return reject(
            Error(
              "Invalid response. Refresh to check whether the file was saved.",
            ),
          );
        }
        if (xhr.status >= 200 && xhr.status < 300) resolve();
        else {
          const error = Error(data.error || "Upload failed");
          error.uploadConflict = xhr.status === 409 && data.upload_conflict === true;
          reject(error);
        }
      };
      xhr.onerror = () =>
        reject(
          Error(
            "Connection lost. Refresh to check the destination before retrying.",
          ),
        );
      xhr.onabort = () => reject(Error("Upload cancelled."));
      xhr.send(file);
    });
  }
  async function upload(files) {
    if (busy || loading || !root || !available || !files.length) return;
    const where = { root, path };
    busy = true;
    cancelled = false;
    controls();
    message("");
    $("transfer").hidden = false;
    let completed = 0;
    try {
      for (const [index, file] of [...files].entries()) {
        if (cancelled) break;
        if (file.size > 8 * 1024 ** 3)
          throw Error(file.name + " exceeds the 8 GiB file limit.");
        // Both the picker and drag/drop use this path. Check on One for each
        // item: a cached/truncated listing misses conflicts and repeated names.
        for (;;) {
          $("transfer-name").textContent = "Uploading " + file.name;
          $("transfer-status").textContent = "Checking destination…";
          $("progress").value = 0;
          uploadCheck = new AbortController();
          const existing = await request("upload-check", { name: file.name }, "GET", where, uploadCheck.signal);
          uploadCheck = null;
          if (cancelled) break;
          if (existing.exists && !await confirmReplacement(file, where, existing)) {
            cancelled = true;
            break;
          }
          if (cancelled) break;
          try {
            await uploadOne(file, where, index, files.length, existing.version);
            completed++;
            break;
          } catch (error) {
            if (!error.uploadConflict) throw error;
            xhr = null;
            // The target appeared or changed after the check/confirmation.
            // Recheck and ask again; never convert a conflict into silent replace.
          }
        }
      }
      message(
        completed +
          " file(s) uploaded." +
          (cancelled ? " Remaining uploads cancelled." : ""),
      );
    } catch (error) {
      message(
        (cancelled ? "Upload cancelled." : error.message) + " " + completed + " file(s) uploaded.",
        !cancelled,
      );
    } finally {
      uploadCheck?.abort();
      uploadCheck = null;
      xhr = null;
      busy = false;
      $("transfer").hidden = true;
      $("picker").value = "";
      await navigate(where.root, where.path);
    }
  }
  $("picker").onchange = () => upload($("picker").files);
  $("cancel").onclick = () => {
    cancelled = true;
    finishReplacement(false);
    uploadCheck?.abort();
    xhr?.abort();
  };
  function download() {
    const a = document.createElement("a");
    a.href = url("download", { name: selected });
    a.download = selected;
    document.body.append(a);
    a.click();
    a.remove();
  }
  for (const button of document.querySelectorAll("[data-action]"))
    button.onclick = () => runAction(button.dataset.action);
  $("up").onclick = () =>
    navigate(root, path.split("/").slice(0, -1).join("/"));
  $("hidden").onchange = render;
  // Only the file list replaces the browser menu. Ordinary page content keeps it.
  const menu = $("context-menu");
  let menuAnchor = null;
  function closeMenu(restoreFocus = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    if (restoreFocus && menuAnchor?.isConnected) menuAnchor.focus();
  }
  function showMenu(event, entry = null) {
    if (busy || loading || (entry && entry.kind === "unsupported")) return;
    event.preventDefault();
    event.stopPropagation();
    selected = entry?.name || null;
    render();
    menuAnchor = entry
      ? [...$("entries").children]
          .find((row) => row.dataset.name === entry.name)
          ?.querySelector(".filename")
      : $("upload");
    for (const button of menu.querySelectorAll("[data-action]")) {
      const kind = button.dataset.action;
      button.hidden = entry
        ? !["open", "download", "copy", "rename", "delete"].includes(kind) ||
          (kind === "open" && entry.kind !== "directory") ||
          (kind === "download" && entry.kind !== "file")
        : !["upload", "mkdir", "refresh"].includes(kind);
    }
    menu.querySelector("hr").hidden = !entry;
    menu.hidden = false;
    const anchor = menuAnchor?.getBoundingClientRect();
    const x = event.clientX || anchor?.left || 8;
    const y = event.clientY || anchor?.bottom || 8;
    const bounds = menu.getBoundingClientRect();
    menu.style.left =
      Math.max(8, Math.min(x, document.documentElement.clientWidth - bounds.width - 8)) + "px";
    menu.style.top =
      Math.max(8, Math.min(y, innerHeight - bounds.height - 8)) + "px";
    menu.querySelector("button:not([hidden]):not(:disabled)")
      ?.focus({ preventScroll: true });
  }
  $("dropzone").querySelector(".table-wrap").oncontextmenu = (event) => {
    if (!event.target.closest("tbody tr")) showMenu(event);
  };
  menu.onkeydown = (event) => {
    if (event.key === "Escape" || event.key === "Tab") {
      if (event.key === "Escape") event.preventDefault();
      closeMenu(true);
      return;
    }
    const buttons = [...menu.querySelectorAll("button:not([hidden]):not(:disabled)")];
    const index = buttons.indexOf(document.activeElement);
    let next;
    if (event.key === "ArrowDown") next = (index + 1) % buttons.length;
    if (event.key === "ArrowUp")
      next = (index - 1 + buttons.length) % buttons.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End") next = buttons.length - 1;
    if (next !== undefined) {
      event.preventDefault();
      buttons[next]?.focus();
    }
  };
  document.addEventListener("pointerdown", (event) => {
    if (!menu.contains(event.target)) closeMenu();
  });
  document.addEventListener("scroll", (event) => {
    if (!menu.contains(event.target)) closeMenu();
  }, true);
  window.addEventListener("resize", () => closeMenu());
  window.addEventListener("blur", () => closeMenu());
  let depth = 0;
  const drop = $("dropzone");
  function fileDrag(event) {
    return [...(event.dataTransfer?.types || [])].includes("Files");
  }
  function canDropFiles() {
    return actionEnabled("upload") && !$("dialog").open;
  }
  function updateDropHint() {
    const allowed = canDropFiles();
    if (!allowed) {
      depth = 0;
      drop.classList.remove("dragging");
    }
    $("drop-hint").classList.toggle("unavailable", !allowed);
    const title = allowed
      ? drop.classList.contains("dragging") ? "Release to upload files" : "Drop files here to upload"
      : loading ? "Loading folder…" : "Upload unavailable";
    const destination = allowed ? "Upload to: " + displayPath({ root, path })
      : busy ? "Wait for the current operation to finish."
        : $("dialog").open ? "Close the dialog to upload files."
          : loading ? "Wait for the folder to open." : "Choose a folder to upload files.";
    // Keep these text nodes stable while dragover crosses their child elements.
    if ($("drop-title").textContent !== title) $("drop-title").textContent = title;
    if ($("drop-destination").textContent !== destination) $("drop-destination").textContent = destination;
  }
  function resetDrop() {
    depth = 0;
    drop.classList.remove("dragging");
    updateDropHint();
  }
  drop.ondragenter = (event) => {
    if (!fileDrag(event)) return;
    event.preventDefault();
    event.stopPropagation();
    closeMenu();
    depth++;
    if (canDropFiles()) drop.classList.add("dragging");
    updateDropHint();
  };
  drop.ondragover = (event) => {
    if (!fileDrag(event)) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = canDropFiles() ? "copy" : "none";
    if (canDropFiles()) drop.classList.add("dragging");
    updateDropHint();
  };
  drop.ondragleave = () => {
    if (--depth <= 0) resetDrop();
  };
  drop.ondrop = (event) => {
    if (!fileDrag(event)) return;
    event.preventDefault();
    event.stopPropagation();
    resetDrop();
    if (!canDropFiles()) {
      message("Open a folder and finish the current action before uploading files.", true);
      return;
    }
    // A directory can appear as a zero-byte File. Refuse it explicitly rather
    // than uploading that placeholder and silently losing its contents.
    if ([...(event.dataTransfer.items || [])].some((item) => item.webkitGetAsEntry?.()?.isDirectory)) {
      message("Folder uploads are not supported. Choose the files inside the folder.", true);
      return;
    }
    upload([...event.dataTransfer.files]);
  };
  // An OS file dropped outside the list must not navigate away from Files.
  document.addEventListener("dragover", (event) => {
    if (!fileDrag(event)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "none";
  });
  document.addEventListener("drop", (event) => {
    if (!fileDrag(event)) return;
    event.preventDefault();
    resetDrop();
    if (canDropFiles()) message("Drop files into the file list to upload.", true);
  });
  document.addEventListener("dragleave", (event) => {
    if (event.clientX <= 0 || event.clientY <= 0 || event.clientX >= innerWidth || event.clientY >= innerHeight)
      resetDrop();
  });
  window.addEventListener("dragend", resetDrop);
  window.addEventListener("blur", resetDrop);
  $("dialog").addEventListener("close", resetDrop);
  window.addEventListener("beforeunload", (event) => {
    if (busy) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
  refresh();
})();
