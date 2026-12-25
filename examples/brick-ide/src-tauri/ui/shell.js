    function collectRequestParams(evt) {
      const rawParams = evt.detail?.requestConfig?.parameters;
      if (!rawParams) {
        return null;
      }
      const out = {};
      if (rawParams instanceof FormData) {
        for (const [k, v] of rawParams.entries()) {
          out[k] = v;
        }
        return Object.keys(out).length > 0 ? out : null;
      }
      if (typeof rawParams === "object") {
        for (const [k, v] of Object.entries(rawParams)) {
          if (v !== undefined) {
            out[k] = v;
          }
        }
        return Object.keys(out).length > 0 ? out : null;
      }
      return null;
    }

    (function setupHtmxTauriBridge() {
      document.addEventListener("htmx:beforeRequest", function (evt) {
        const tauri = window.__TAURI__;
        if (!tauri || !tauri.core || typeof tauri.core.invoke !== "function") {
          return;
        }
        const path = evt.detail?.pathInfo?.requestPath || "";
        if (
          !path.startsWith("/slots/") &&
          !path.startsWith("/commands/") &&
          !path.startsWith("/bricks") &&
          !path.startsWith("/files/") &&
          !path.startsWith("/buffers") &&
          path !== "/events"
        ) {
          return;
        }
        evt.preventDefault();
        const method = (evt.detail?.requestConfig?.verb || "GET").toUpperCase();
        const elt = evt.detail?.elt;
        const target = evt.detail?.target;
        const swapStyle =
          (elt && elt.getAttribute && elt.getAttribute("hx-swap")) ||
          (target && target.getAttribute && target.getAttribute("hx-swap")) ||
          "innerHTML";
        const params = collectRequestParams(evt);

        tauri.core
          .invoke("htmx_request", { method: method, path: path, params: params })
          .then(function (html) {
            if (swapStyle === "none") {
              return;
            }
            if (window.htmx && target) {
              window.htmx.swap(target, html, { swapStyle: swapStyle });
            } else if (target) {
              target.innerHTML = html;
            }
          })
          .catch(function (err) {
            console.error("HTMX Tauri bridge error:", err);
          });
      });
    })();

    function brickShell() {
      return {
        bufferId: null,
        bufferPath: null,
        content: "",
        version: 1,
        isDirty: false,
        showEvents: true,
        showBricks: true,
        showLeftSidebar: true,
        showBottomPanel: true,
        openMenu: null,
        mainEditorOccupied: false,
        mainEditorFallback: false,
        bricks: [],
        get isFileMenuOpen() {
          return this.openMenu === "file";
        },
        get isEditMenuOpen() {
          return this.openMenu === "edit";
        },
        get isViewMenuOpen() {
          return this.openMenu === "view";
        },
        get fileMenuExpanded() {
          return this.openMenu === "file" ? "true" : "false";
        },
        get editMenuExpanded() {
          return this.openMenu === "edit" ? "true" : "false";
        },
        get viewMenuExpanded() {
          return this.openMenu === "view" ? "true" : "false";
        },
        get fileMenuLabel() {
          return this.openMenu === "file" ? "File ▾" : "File";
        },
        get editMenuLabel() {
          return this.openMenu === "edit" ? "Edit ▾" : "Edit";
        },
        get viewMenuLabel() {
          return this.openMenu === "view" ? "View ▾" : "View";
        },
        get brickManagerMenuLabel() {
          return this.showBricks ? "Hide Brick Manager" : "Show Brick Manager";
        },
        get eventBusMenuLabel() {
          return this.showEvents ? "Hide Event Bus" : "Show Event Bus";
        },
        get bricksButtonClass() {
          return this.showBricks ? "active" : "";
        },
        get hasNoBricks() {
          return this.bricks.length === 0;
        },
        get showFallbackEditor() {
          return !this.mainEditorOccupied || this.mainEditorFallback;
        },
        get bufferIdLabel() {
          return this.bufferId ?? "-";
        },
        get dirtyLabel() {
          return this.isDirty ? "Modified" : "Saved";
        },
        closeMenu() {
          this.openMenu = null;
        },
        toggleFileMenu() {
          this.toggleMenu("file");
        },
        toggleEditMenu() {
          this.toggleMenu("edit");
        },
        toggleViewMenu() {
          this.toggleMenu("view");
        },
        openFileModal() {
          this.openModal("/files/open");
        },
        openWorkspaceModal() {
          this.openModal("/workspace/open");
        },
        openSaveAsModal() {
          this.openModal("/files/save");
        },
        toggleBricks() {
          this.showBricks = !this.showBricks;
        },
        hideBricks() {
          this.showBricks = false;
        },
        toggleEvents() {
          this.showEvents = !this.showEvents;
        },
        brickBadgeClass(b) {
          return b.loaded ? "badge-clean" : "badge-dirty";
        },
        brickSlotValue(b) {
          return b.slot_override || "";
        },
        onBrickSlotChange(evt) {
          const brickId = evt?.target?.dataset?.brickId;
          if (brickId) {
            this.changeBrickSlot(brickId, evt.target.value);
          }
        },
        onToggleBrick(evt) {
          const brickId = evt?.currentTarget?.dataset?.brickId;
          const brick = this.bricks.find((item) => item.id === brickId);
          if (brick) {
            this.toggleBrick(brick);
          }
        },
        brickDefaultSlotLabel(b) {
          return "Default (" + (b.default_slot || "Headless") + ")";
        },
        brickToggleButtonClass(b) {
          return b.loaded ? "btn-ghost" : "btn-primary";
        },
        isBrickToggleDisabled(b) {
          return !b.enabled || Boolean(b.error);
        },
        brickToggleLabel(b) {
          return b.loaded ? "Unload" : "Load";
        },
        closeActiveBuffer() {
          this.openMenu = null;
          if (this.bufferId) {
            htmx.ajax("POST", "/commands/core.close_buffer", {
              target: "#slot-left-sidebar-host",
              swap: "innerHTML",
              values: { buffer_id: this.bufferId },
            });
          }
        },
        revertActiveBuffer() {
          this.openMenu = null;
          if (this.bufferId) {
            htmx.ajax("POST", "/commands/core.revert_buffer", {
              target: "#slot-left-sidebar-host",
              swap: "innerHTML",
              values: { buffer_id: this.bufferId },
            });
          }
        },
        async init() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;

          const snap = await tauri.core.invoke("get_active_buffer");
          if (snap) {
            this.applySnapshot(snap);
          }

          await this.refreshBricks();

          window.addEventListener("keydown", (evt) => {
            if (evt.key === "Escape") {
              evt.preventDefault();
              this.openMenu = null;
              this.clearModal();
              this.closePalette();
              return;
            }
            const mod = evt.ctrlKey || evt.metaKey;
            if (!mod) return;
            const key = evt.key.toLowerCase();
            if (key === "p") {
              evt.preventDefault();
              this.openPalette();
            } else if (key === "s") {
              evt.preventDefault();
              if (this.bufferPath) {
                htmx.ajax("POST", "/commands/core.save_file", {
                  target: "#slot-left-sidebar-host",
                  swap: "innerHTML",
                  values: { buffer_id: this.bufferId },
                });
              } else {
                htmx.ajax("GET", "/files/save", {
                  target: "#slot-modal-host",
                  swap: "innerHTML",
                });
              }
            } else if (key === "o") {
              evt.preventDefault();
              this.closePalette();
              htmx.ajax("GET", "/files/open", {
                target: "#slot-modal-host",
                swap: "innerHTML",
              });
            } else if (key === "w") {
              evt.preventDefault();
              if (this.bufferId) {
                htmx.ajax("POST", "/commands/core.close_buffer", {
                  target: "#slot-left-sidebar-host",
                  swap: "innerHTML",
                  values: { buffer_id: this.bufferId },
                });
              }
            } else if (key === "b") {
              evt.preventDefault();
              this.toggleLeftSidebar();
            } else if (evt.key === "`") {
              evt.preventDefault();
              this.toggleBottomPanel();
            } else if (key === "z" && evt.shiftKey) {
              evt.preventDefault();
              this.redo();
            } else if (key === "z") {
              evt.preventDefault();
              this.undo();
            }
          });

          if (tauri.event && typeof tauri.event.listen === "function") {
            await tauri.event.listen("ui:slot_refresh", () => {
              window.addEventListener("brick:editor-fallback", (evt) => {
            this.mainEditorFallback = Boolean(evt.detail && evt.detail.active);
          });

          document.addEventListener("htmx:afterSwap", (evt) => {
            const target = evt.detail?.target;
            if (target && target.id === "slot-main-editor-host") {
              const onlyEmptyPlaceholder =
                target.children.length === 1 &&
                target.firstElementChild.id === "slot-main-editor" &&
                target.firstElementChild.innerHTML.trim() === "";
              this.mainEditorOccupied = target.children.length > 0 && !onlyEmptyPlaceholder;
              if (!this.mainEditorOccupied) {
                this.mainEditorFallback = false;
              }
            }
          });

          document.body.dispatchEvent(new CustomEvent("brick:slot-refresh"));
            });
            await tauri.event.listen("brick:event", (event) => {
              document.body.dispatchEvent(new CustomEvent("brick:event"));
              const topic = event && event.payload && event.payload.topic;
              if (typeof topic === "string" && topic.length > 0) {
                const domTopic = "brick:" + topic.replace(/:/g, "-");
                window.dispatchEvent(new CustomEvent(domTopic, { detail: event.payload }));
                if (
                  topic === "buffer:opened" ||
                  topic === "buffer:active_changed" ||
                  topic === "buffer:closed" ||
                  topic === "workspace:file_saved"
                ) {
                  this.refreshEditor();
                }
                if (
                  topic === "brick:loaded" ||
                  topic === "brick:unloaded" ||
                  topic === "brick:slot_changed" ||
                  topic === "brick:theme_changed"
                ) {
                  this.refreshBricks();
                  window.addEventListener("brick:editor-fallback", (evt) => {
            this.mainEditorFallback = Boolean(evt.detail && evt.detail.active);
          });

          document.addEventListener("htmx:afterSwap", (evt) => {
            const target = evt.detail?.target;
            if (target && target.id === "slot-main-editor-host") {
              const onlyEmptyPlaceholder =
                target.children.length === 1 &&
                target.firstElementChild.id === "slot-main-editor" &&
                target.firstElementChild.innerHTML.trim() === "";
              this.mainEditorOccupied = target.children.length > 0 && !onlyEmptyPlaceholder;
              if (!this.mainEditorOccupied) {
                this.mainEditorFallback = false;
              }
            }
          });

          document.body.dispatchEvent(new CustomEvent("brick:slot-refresh"));
                }
              }
            });
          }

          window.addEventListener("brick:editor-fallback", (evt) => {
            this.mainEditorFallback = Boolean(evt.detail && evt.detail.active);
          });

          document.addEventListener("htmx:afterSwap", (evt) => {
            const target = evt.detail?.target;
            if (target && target.id === "slot-main-editor-host") {
              const onlyEmptyPlaceholder =
                target.children.length === 1 &&
                target.firstElementChild.id === "slot-main-editor" &&
                target.firstElementChild.innerHTML.trim() === "";
              this.mainEditorOccupied = target.children.length > 0 && !onlyEmptyPlaceholder;
              if (!this.mainEditorOccupied) {
                this.mainEditorFallback = false;
              }
            }
          });

          document.body.dispatchEvent(new CustomEvent("brick:slot-refresh"));
          document.body.dispatchEvent(new CustomEvent("brick:event"));
        },
        toggleMenu(name) {
          this.openMenu = this.openMenu === name ? null : name;
        },
        async refreshEditor() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          try {
            const snap = await tauri.core.invoke("get_active_buffer");
            if (snap) {
              this.applySnapshot(snap);
            }
          } catch (err) {
            console.error("Editor refresh failed:", err);
          }
        },
        async openModal(path) {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          this.openMenu = null;
          try {
            const html = await tauri.core.invoke("htmx_request", {
              method: "GET",
              path: path,
              params: null,
            });
            const host = document.querySelector("#slot-modal-host");
            if (host) {
              host.innerHTML = html;
            }
          } catch (err) {
            console.error("Failed to load modal fragment:", err);
          }
        },
        openPalette() {
          this.openMenu = null;
          this.clearModal();
          if (window.htmx) {
            window.htmx.ajax("GET", "/palette", {
              target: "#slot-command-palette-host",
              swap: "innerHTML",
            });
          }
        },
        closePalette() {
          const host = document.getElementById("slot-command-palette-host");
          if (host && host.innerHTML.trim() !== "" && window.htmx) {
            window.htmx.ajax("POST", "/palette/close", {
              target: "#slot-command-palette-host",
              swap: "innerHTML",
            });
          }
        },
        toggleLeftSidebar() {
          this.showLeftSidebar = !this.showLeftSidebar;
          const el = document.getElementById("slot-left-sidebar-host");
          if (el) el.style.display = this.showLeftSidebar ? "" : "none";
        },
        toggleBottomPanel() {
          this.showBottomPanel = !this.showBottomPanel;
          const el = document.getElementById("slot-bottom-panel-host");
          if (el) el.style.display = this.showBottomPanel ? "" : "none";
        },
        async clearModal() {
          const host = document.querySelector("#slot-modal-host");
          if (!host || host.innerHTML === "") {
            return;
          }
          const tauri = window.__TAURI__;
          if (tauri && tauri.core) {
            try {
              await tauri.core.invoke("htmx_request", {
                method: "GET",
                path: "/files/close",
                params: null,
              });
            } catch (err) {
              console.error("Failed to close modal:", err);
            }
          }
          host.innerHTML = "";
        },
        async newBuffer() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          this.openMenu = null;
          try {
            const snap = await tauri.core.invoke("create_buffer", { initialContent: "" });
            this.applySnapshot(snap);
          } catch (err) {
            console.error("Failed to create buffer:", err);
          }
        },
        async refreshBricks() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          try {
            const rawBricks = await tauri.core.invoke("list_bricks");
            this.bricks = rawBricks.map((b) => ({
              ...b,
              badgeClass: b.loaded ? "badge-clean" : "badge-dirty",
              slotValue: b.slot_override || "",
              defaultSlotLabel: "Default (" + (b.default_slot || "Headless") + ")",
              toggleButtonClass: b.loaded ? "btn-ghost" : "btn-primary",
              toggleDisabled: !b.enabled || Boolean(b.error),
              toggleLabel: b.loaded ? "Unload" : "Load",
            }));
          } catch (err) {
            console.error("Failed to list bricks:", err);
          }
        },
        async toggleBrick(brick) {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          try {
            if (brick.loaded) {
              await tauri.core.invoke("unload_brick", { brickId: brick.id });
            } else {
              await tauri.core.invoke("load_brick", { brickId: brick.id });
            }
            await this.refreshBricks();
            window.addEventListener("brick:editor-fallback", (evt) => {
            this.mainEditorFallback = Boolean(evt.detail && evt.detail.active);
          });

          document.addEventListener("htmx:afterSwap", (evt) => {
            const target = evt.detail?.target;
            if (target && target.id === "slot-main-editor-host") {
              const onlyEmptyPlaceholder =
                target.children.length === 1 &&
                target.firstElementChild.id === "slot-main-editor" &&
                target.firstElementChild.innerHTML.trim() === "";
              this.mainEditorOccupied = target.children.length > 0 && !onlyEmptyPlaceholder;
              if (!this.mainEditorOccupied) {
                this.mainEditorFallback = false;
              }
            }
          });

          document.body.dispatchEvent(new CustomEvent("brick:slot-refresh"));
          } catch (err) {
            console.error("Brick lifecycle toggle error:", err);
          }
        },
        async changeBrickSlot(brickId, slotValue) {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core) return;
          try {
            await tauri.core.invoke("set_brick_slot", {
              brickId: brickId,
              slot: slotValue ? slotValue : null,
            });
            await this.refreshBricks();
            window.addEventListener("brick:editor-fallback", (evt) => {
            this.mainEditorFallback = Boolean(evt.detail && evt.detail.active);
          });

          document.addEventListener("htmx:afterSwap", (evt) => {
            const target = evt.detail?.target;
            if (target && target.id === "slot-main-editor-host") {
              const onlyEmptyPlaceholder =
                target.children.length === 1 &&
                target.firstElementChild.id === "slot-main-editor" &&
                target.firstElementChild.innerHTML.trim() === "";
              this.mainEditorOccupied = target.children.length > 0 && !onlyEmptyPlaceholder;
              if (!this.mainEditorOccupied) {
                this.mainEditorFallback = false;
              }
            }
          });

          document.body.dispatchEvent(new CustomEvent("brick:slot-refresh"));
          } catch (err) {
            console.error("Brick slot change error:", err);
          }
        },
        applySnapshot(snap) {
          this.bufferId = snap.id;
          this.bufferPath = snap.path || null;
          this.content = snap.content;
          this.version = snap.version;
          this.isDirty = snap.is_dirty;
        },
        async syncBuffer() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core || this.bufferId === null) return;
          // Capture the target buffer and content at input time: if the active buffer is
          // switched (explorer open, core command) while this debounced call is in flight,
          // the stale result must never clobber the newly active buffer's editor state.
          const targetId = this.bufferId;
          const targetContent = this.content;
          try {
            const snap = await tauri.core.invoke("set_buffer_content", {
              bufferId: targetId,
              content: targetContent,
            });
            if (snap && snap.id === this.bufferId) {
              this.version = snap.version;
              this.isDirty = snap.is_dirty;
            }
          } catch (err) {
            console.error("Buffer sync failed:", err);
          }
        },
        async undo() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core || this.bufferId === null) return;
          const snap = await tauri.core.invoke("undo_buffer", { bufferId: this.bufferId });
          this.applySnapshot(snap);
        },
        async redo() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core || this.bufferId === null) return;
          const snap = await tauri.core.invoke("redo_buffer", { bufferId: this.bufferId });
          this.applySnapshot(snap);
        },
        async save() {
          const tauri = window.__TAURI__;
          if (!tauri || !tauri.core || this.bufferId === null) return;
          this.openMenu = null;
          // Buffers already tied to a workspace file persist in place via core.save_file;
          // untitled buffers route through the Save As modal flow.
          if (this.bufferPath) {
            try {
              await tauri.core.invoke("dispatch_command", {
                command: "core.save_file",
                payload: {},
              });
              await this.refreshEditor();
            } catch (err) {
              console.error("Save failed:", err);
              await this.openModal("/files/save");
            }
            return;
          }
          await this.openModal("/files/save");
        },
      };
    }
