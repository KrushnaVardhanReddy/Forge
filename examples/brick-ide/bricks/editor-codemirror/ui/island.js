
// Spec 010: buffer-local find/replace dispatches through core.buffer_replace_all
// so undo, dirty state, and buffer:changed events remain core-owned.
window.brickEditorReplaceAll = function (find, replace, opts) {
  var payload = Object.assign({ find: find, replace: replace }, opts || {});
  if (window.brickDispatchCommand) {
    return window.brickDispatchCommand("core.buffer_replace_all", payload);
  }
  return Promise.resolve(null);
};
