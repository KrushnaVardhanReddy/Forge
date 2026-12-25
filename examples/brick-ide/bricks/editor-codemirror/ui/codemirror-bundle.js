(function (global) {
  "use strict";

  var MAX_ISLAND_BYTES = 1024 * 1024;
  var DEBOUNCE_MS = 75;
  var encoder = new TextEncoder();

  function utf8ByteLen(str) {
    return encoder.encode(str || "").length;
  }

  function modeForPath(path) {
    if (!path || typeof path !== "string") return "text";
    var lower = path.toLowerCase();
    if (lower.endsWith(".rs")) return "rust";
    if (lower.endsWith(".toml")) return "toml";
    if (lower.endsWith(".html") || lower.endsWith(".htm")) return "html";
    if (lower.endsWith(".json")) return "json";
    return "text";
  }

  function mountEditorIsland() {
    var root = document.querySelector(".cm-island-root");
    if (!root || root.dataset.mounted === "true") return;
    root.dataset.mounted = "true";

    root.style.cssText =
      "display:flex;flex-direction:column;height:100%;width:100%;background:var(--bg,#1e1e2e);color:var(--text,#cdd6f4);font-family:monospace;";

    var header = document.createElement("div");
    header.className = "cm-island-bar";
    header.style.cssText =
      "display:flex;justify-content:space-between;align-items:center;padding:4px 10px;background:var(--panel,#181825);border-bottom:1px solid rgba(255,255,255,0.08);font-size:12px;";

    var modeLabel = document.createElement("span");
    modeLabel.className = "cm-island-mode";
    modeLabel.style.color = "var(--accent,#89b4fa)";
    modeLabel.textContent = "mode: text";

    var notice = document.createElement("span");
    notice.className = "cm-island-notice";
    notice.style.display = "none";

    header.appendChild(modeLabel);
    header.appendChild(notice);

    var textarea = document.createElement("textarea");
    textarea.className = "cm-island-surface";
    textarea.spellcheck = false;
    textarea.style.cssText =
      "flex:1;width:100%;border:0;outline:none;resize:none;padding:12px;background:var(--bg,#1e1e2e);color:var(--text,#cdd6f4);font-family:inherit;font-size:13px;line-height:1.5;tab-size:4;";

    root.appendChild(header);
    root.appendChild(textarea);

    var activeBufferId = null;
    var activeVersion = 0;
    var lastCommittedByteLen = 0;
    var pendingLocalVersion = null;
    var debounceTimer = null;
    var viewStateByBuffer = new Map();

    function saveViewState() {
      if (activeBufferId == null) return;
      viewStateByBuffer.set(activeBufferId, {
        selectionStart: textarea.selectionStart,
        selectionEnd: textarea.selectionEnd,
        scrollTop: textarea.scrollTop,
        scrollLeft: textarea.scrollLeft,
      });
    }

    function restoreViewState(bufferId) {
      var st = viewStateByBuffer.get(bufferId);
      if (!st) return;
      textarea.selectionStart = st.selectionStart;
      textarea.selectionEnd = st.selectionEnd;
      textarea.scrollTop = st.scrollTop;
      textarea.scrollLeft = st.scrollLeft;
    }

    function setFallbackActive(active) {
      global.dispatchEvent(
        new CustomEvent("brick:editor-fallback", { detail: { active: active } })
      );
    }

    function applySnapshot(snap, isExternalChange) {
      if (!snap || !root.isConnected) return;
      var byteLen = utf8ByteLen(snap.content);
      if (byteLen > MAX_ISLAND_BYTES) {
        textarea.style.display = "none";
        notice.style.display = "inline";
        notice.textContent = "Document exceeds 1 MiB; using fallback editor.";
        setFallbackActive(true);
        return;
      }
      textarea.style.display = "block";
      notice.style.display = "none";
      setFallbackActive(false);

      if (
        isExternalChange &&
        snap.id === activeBufferId &&
        pendingLocalVersion !== null &&
        snap.version === pendingLocalVersion
      ) {
        pendingLocalVersion = null;
        activeVersion = snap.version || 0;
        return;
      }

      if (snap.id !== activeBufferId) {
        saveViewState();
        activeBufferId = snap.id;
        textarea.value = snap.content || "";
        lastCommittedByteLen = byteLen;
        restoreViewState(activeBufferId);
      } else if (snap.version !== activeVersion || textarea.value !== snap.content) {
        textarea.value = snap.content || "";
        lastCommittedByteLen = byteLen;
      }
      activeVersion = snap.version || 0;
      modeLabel.textContent = "mode: " + modeForPath(snap.path);
    }

    async function syncFromCore(isExternalChange) {
      if (!root.isConnected) {
        cleanup();
        return;
      }
      var tauri = global.__TAURI__;
      if (!tauri || !tauri.core || typeof tauri.core.invoke !== "function") return;
      try {
        var snap = await tauri.core.invoke("get_active_buffer");
        applySnapshot(snap, isExternalChange);
      } catch (err) {
        console.error("CodeMirror island sync failed:", err);
      }
    }

    textarea.addEventListener("input", function () {
      if (debounceTimer) clearTimeout(debounceTimer);
      var targetBufferId = activeBufferId;
      var targetByteLen = lastCommittedByteLen;
      var nextText = textarea.value;
      debounceTimer = setTimeout(async function () {
        var tauri = global.__TAURI__;
        if (!tauri || !tauri.core || targetBufferId == null || !root.isConnected) return;
        try {
          var snap = await tauri.core.invoke("apply_buffer_edit", {
            bufferId: targetBufferId,
            edit: {
              Replace: {
                start: 0,
                end: targetByteLen,
                text: nextText,
              },
            },
          });
          if (targetBufferId === activeBufferId) {
            lastCommittedByteLen = utf8ByteLen(nextText);
            if (snap) {
              activeVersion = snap.version || activeVersion;
              pendingLocalVersion = snap.version || null;
            }
          }
        } catch (err) {
          console.error("CodeMirror island apply_buffer_edit failed:", err);
        }
      }, DEBOUNCE_MS);
    });

    function onOpened() {
      syncFromCore(false);
    }
    function onActiveChanged() {
      syncFromCore(false);
    }
    function onChanged() {
      syncFromCore(true);
    }

    function cleanup() {
      if (debounceTimer) clearTimeout(debounceTimer);
      global.removeEventListener("brick:buffer-opened", onOpened);
      global.removeEventListener("brick:buffer-active_changed", onActiveChanged);
      global.removeEventListener("brick:buffer-closed", onActiveChanged);
      global.removeEventListener("brick:buffer-reverted", onActiveChanged);
      global.removeEventListener("brick:buffer-changed", onChanged);
    }

    global.addEventListener("brick:buffer-opened", onOpened);
    global.addEventListener("brick:buffer-active_changed", onActiveChanged);
    global.addEventListener("brick:buffer-closed", onActiveChanged);
    global.addEventListener("brick:buffer-reverted", onActiveChanged);
    global.addEventListener("brick:buffer-changed", onChanged);

    syncFromCore(false);
  }

  global.BrickCodeMirror = {
    modeForPath: modeForPath,
    mountEditorIsland: mountEditorIsland,
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountEditorIsland);
  } else {
    mountEditorIsland();
  }
})(window);
