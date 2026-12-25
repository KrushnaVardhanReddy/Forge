# Forge

### An AI-Native, HTML-First Desktop & Web Application Framework

**Build complete desktop and web applications (with future mobile support) using HTML, CSS, HTMX and your preferred backend language. Let AI agents build, debug, test and ship them through MCP.**

> Write less frontend JavaScript. Build more applications. Give AI agents access to the entire development lifecycle.

---

## 1. Introduction

Forge is a proposed cross-platform desktop and web application framework (with future mobile support) designed from the ground up for AI-assisted development.

It combines the simplicity of web technologies with the power of native desktop applications and the flexibility of the Model Context Protocol (MCP).

Unlike conventional desktop frameworks that encourage developers to build complex JavaScript frontend applications, Forge prioritizes:

- HTML-first frontend development.
- CSS for styling.
- HTMX for frontend interactions.
- Rust-powered native runtime.
- Backend-driven UI rendering.
- Support for multiple backend languages.
- Built-in database and application services.
- Native operating system integrations.
- First-class MCP support.
- AI-assisted coding, debugging and testing.

Forge aims to make it possible for any compatible AI coding agent to create complete desktop applications without requiring a particular frontend framework or AI provider.

## 2. Core Philosophy

Forge is built around six principles.

### 2.1 HTML First

HTML is the primary UI language.

Developers should be able to create desktop interfaces using familiar web technologies without requiring React, Vue, Angular or another JavaScript framework.

### 2.2 Backend-Driven UI

The backend can generate HTML and return it directly to the frontend.

HTMX handles requests and DOM updates.

The developer does not need to build a separate JSON-to-UI rendering layer for ordinary application interactions.

### 2.3 JavaScript Optional

Forge does not require developers to write JavaScript for ordinary application functionality.

The underlying WebView may execute JavaScript internally, and libraries such as HTMX use JavaScript internally, but application development should not depend on developer-authored JavaScript.

### 2.4 Language Freedom

Rust is the primary native runtime language.

However, application backends should support additional languages through a standardized adapter architecture.

Potential languages:

- Rust
- Go
- Python
- Other HTTP-compatible backend runtimes

### 2.5 MCP Native

MCP is a fundamental part of Forge's architecture.

AI agents should be able to inspect projects, modify files, execute commands, inspect running applications, troubleshoot errors and run tests.

### 2.6 Cross-Platform

Forge targets:

- **Desktop:** Windows, macOS, Linux (using operating-system WebViews rather than bundling a browser engine)
- **Web:** Standard web server deployment (`forge serve` / `forge build --target web`)
- **Mobile (Future):** iOS and Android

---

## 3. Architecture

Forge consists of five major components.

### 3.1 Forge Core

The native runtime responsible for:

- Application lifecycle.
- Window management.
- WebView initialization.
- Native operating system integration.
- Application permissions.
- IPC.
- Process management.
- Asset serving.

**Primary technology:** Rust.

### 3.2 Forge Web

The frontend rendering environment.

Supported technologies:

- HTML5
- CSS3
- HTMX
- Alpine.js (optional)
- Web Components
- SVG
- Canvas
- WebAssembly
- Tailwind CSS (optional)
- Bootstrap (optional)

React, Vue, Svelte and other frontend frameworks can be supported through optional integrations.

No frontend framework should be mandatory.

### 3.3 Forge Backend

The backend execution environment.

Responsibilities:

- HTTP routing.
- Application business logic.
- HTML rendering.
- Form processing.
- Database access.
- Authentication.
- Background tasks.
- API endpoints.
- Real-time communication.

Rust should be the default backend implementation.

Go and Python can be supported through managed backend adapters and child processes.

### 3.4 Forge Bridge

The communication layer between the WebView and native runtime.

It provides:

- Native file dialogs.
- Notifications.
- Window management.
- Filesystem operations.
- Native events.
- OS integration.
- Controlled application permissions.

HTTP (or an in-process custom WebView protocol for Rust backends) should be preferred for normal application interactions.

Native IPC should be reserved for operations requiring direct access to desktop or mobile functionality, behind a capability layer with graceful Web fallbacks.

### 3.5 Forge MCP

The AI-agent integration layer.

Forge exposes development capabilities through an MCP server, focusing on runtime, UI/WebView inspection, logs, and database tools that complement an agent's built-in filesystem and shell tools.

Agents should be able to understand and operate the complete application development environment.

---

## 4. Frontend and Backend Communication

Forge prioritizes HTML-over-the-wire architecture.

Instead of requiring JSON responses for every frontend interaction, the backend can return ready-to-render HTML fragments.

### Example frontend

```html
<!DOCTYPE html>
<html>
<head>
    <title>Forge Application</title>
    <link rel="stylesheet" href="/style.css">
    <script src="/assets/htmx.min.js"></script>
</head>
<body>

    <h1>My Tasks</h1>

    <form hx-post="/tasks"
          hx-target="#task-list"
          hx-swap="beforeend">

        <input name="title" placeholder="Task name">

        <button type="submit">Add Task</button>
    </form>

    <div id="task-list"></div>

</body>
</html>
```

### Example backend

```rust
async fn create_task(
    Form(form): Form<CreateTask>,
    State(db): State<Database>
) -> Html<String> {

    let task = db.insert_task(form.title).await?;

    Html(format!(
        "<div class='task'>{}</div>",
        task.title
    ))
}
```

The actual implementation must handle errors, output escaping and database failures.

### Communication flow

1. User submits a form.
2. HTMX sends an HTTP request.
3. Forge routes the request to the backend.
4. Backend validates the request.
5. Backend executes business logic.
6. Backend interacts with the database.
7. Backend returns HTML.
8. HTMX updates the interface.

No developer-authored JavaScript is necessary for this interaction.

### Supported communication methods

| Method | Purpose |
|---|---|
| HTML responses | Primary UI communication |
| JSON | Structured APIs and external integrations |
| Server-Sent Events | Live application updates |
| WebSockets | Bidirectional communication |
| Native IPC | Desktop operating system functionality |

Forge should not force one communication model for every use case.

---

## 5. Backend Language Architecture

Forge should provide a consistent frontend experience regardless of the backend language.

Proposed architecture:

```text
                  FORGE WEBVIEW
                        |
                  HTTP / HTML
                        |
                  FORGE ROUTER
                        |
          +-------------+-------------+
          |             |             |
         Rust          Go           Python
          |             |             |
          +-------------+-------------+
                        |
                   DATA LAYER
                        |
             libSQL / Turso / External APIs
```

### Rust

Default native runtime and backend.

### Go

Optional managed backend for developers who prefer Go.

### Python

Optional backend for automation, data processing and AI-related applications.

The initial implementation should prioritize Rust and establish the adapter contract before introducing additional language runtimes.

Different backends should not need to run inside the same process. Note that managed child-process backends (Go, Python) target Desktop and Web deployments; future Mobile targets will require a Rust-only core or a remote backend.

---

## 6. Database Integration

Forge should make database integration straightforward.

Initial database support:

- libSQL / Turso as the default local-first database (with optional embedded replicas and remote sync).
- PostgreSQL for external or advanced applications.
- Other databases through adapters.

Planned features:

- Database initialization.
- Schema migrations.
- Query execution.
- Transaction management.
- Connection lifecycle.
- Backup and restore.
- Agent-accessible database inspection.

libSQL / Turso should be the default choice for local-first desktop, web, and mobile applications.

---

## 7. MCP: The Agent Development Interface

MCP is one of Forge's most important features.

Instead of treating AI agents as external coding assistants, Forge provides them with structured access to the development environment.

### Proposed MCP tools

#### Project management

```text
forge.project.create
forge.project.inspect
forge.project.configure
forge.project.dependencies
```

#### Filesystem

```text
forge.files.read
forge.files.write
forge.files.search
forge.files.edit
```

#### Runtime

```text
forge.runtime.start
forge.runtime.stop
forge.runtime.reload
forge.runtime.status
```

#### Frontend inspection

```text
forge.ui.inspect
forge.ui.screenshot
forge.ui.console
forge.ui.network
forge.ui.styles
forge.ui.interact
```

#### Backend debugging

```text
forge.debug.logs
forge.debug.errors
forge.debug.stacktrace
forge.debug.analyze
```

#### Database

```text
forge.database.inspect
forge.database.schema
forge.database.migrate
forge.database.query
```

#### Testing

```text
forge.test.unit
forge.test.integration
forge.test.ui
forge.test.run
```

#### Build and distribution

```text
forge.build
forge.package
forge.release
```

These are proposed tool names, not an existing implementation.

All execution tools should respect project permissions and security boundaries.

---

## 8. AI Agent Development Workflow

Forge should enable agents to complete the entire application development lifecycle.

Example request:

"Build a project management desktop application with authentication, task management, a dashboard, libSQL / Turso storage and dark mode."

The agent should be able to:

1. Understand the application requirements.
2. Create a project architecture.
3. Generate frontend HTML.
4. Generate CSS stylesheets.
5. Implement HTMX interactions.
6. Create backend routes.
7. Configure database schemas.
8. Implement business logic.
9. Launch the application.
10. Inspect the rendered interface.
11. Run automated tests.
12. Identify and fix errors.
13. Rebuild the application.
14. Package the final application.

The agent must verify actual application behavior rather than treating successful compilation as proof of completion.

Forge should remain agent-independent and work with any compatible MCP client.

---

## 9. Project Structure

Proposed default project structure:

```text
my-forge-app/
│
├── forge.config.toml
│
├── src/
│   │
│   ├── frontend/
│   │   ├── index.html
│   │   ├── style.css
│   │   ├── assets/
│   │   ├── pages/
│   │   └── components/
│   │
│   ├── backend/
│   │   ├── routes/
│   │   ├── handlers/
│   │   ├── services/
│   │   ├── models/
│   │   └── database/
│   │
│   └── main.rs
│
├── native/
│   └── permissions/
│
├── migrations/
│
├── tests/
│   ├── unit/
│   ├── integration/
│   └── ui/
│
└── dist/
```

The directory structure should remain flexible and configurable.

Developers should not be forced to use a particular frontend framework, backend language or package manager.

---

## 10. Development Experience

Proposed CLI:

```bash
forge create my-app

cd my-app

forge dev
```

Expected development environment:

```text
FORGE DEVELOPMENT ENVIRONMENT

Starting application...

[OK] Native runtime initialized
[OK] WebView initialized
[OK] Frontend assets loaded
[OK] Backend initialized
[OK] HTTP router initialized
[OK] Database connected
[OK] MCP server started
[OK] Application inspector connected

Application ready.
```

Additional commands:

```bash
forge build
forge test
forge inspect
forge logs
forge doctor
forge package
```

`forge doctor` should diagnose common configuration, dependency and runtime problems.

---

## 11. Security Architecture

Security must be a first-class design requirement.

Planned protections:

- Explicit native API permissions.
- Restricted filesystem access.
- Command execution approvals.
- Sandboxed or isolated backend processes where practical.
- Secure secret storage.
- Dependency auditing.
- Origin validation.
- CSRF protection for HTTP endpoints.
- Content Security Policy.
- Safe HTML rendering and output escaping.
- MCP tool permission controls.
- Human approval for sensitive operations.

The WebView should never receive unrestricted access to native system functionality.

The MCP server should distinguish between read-only tools and tools capable of modifying files, executing processes or changing application state.

---

## 12. Roadmap

### Phase 1: Forge Core

- Rust desktop runtime.
- Cross-platform WebView initialization.
- Window management.
- Static HTML/CSS loading.
- Asset serving.
- Basic application lifecycle.

### Phase 2: Forge Web and Backend

- Built-in HTTP router.
- HTMX integration.
- HTML fragment rendering.
- Form handling.
- Rust backend handlers.
- libSQL / Turso integration.
- Hot reload.

### Phase 3: Forge Bridge

- Native IPC.
- File dialogs.
- Notifications.
- Filesystem APIs.
- Window APIs.
- Permission system.

### Phase 4: Forge MCP

- MCP server.
- Project inspection.
- Filesystem tools.
- Runtime tools.
- Application logs.
- UI inspection.
- Automated troubleshooting.

### Phase 5: Testing and Packaging

- Automated UI testing.
- Integration testing.
- Build automation.
- Windows packaging.
- macOS packaging.
- Linux packaging.

### Phase 6: Multi-language Backends

- Go adapter.
- Python adapter.
- Managed process lifecycle.
- Backend health checks.
- Unified logging and debugging.

### Phase 7: Forge Studio

A dedicated graphical development environment for:

- Project management.
- Agent integration.
- Application previews.
- Live debugging.
- MCP configuration.
- Build management.
- Runtime monitoring.

---

## 13. Design Principles and Non-Goals

Forge should:

- Be a real desktop application framework, not merely an IDE.
- Avoid mandatory JavaScript frontend development.
- Avoid requiring Node.js for basic HTML applications.
- Avoid forcing developers into a single backend language.
- Avoid requiring an external AI provider.
- Avoid building a proprietary browser engine.
- Avoid replacing established web standards with unnecessary custom protocols.

Forge should reuse mature technologies and focus its innovation on their integration, developer experience and agent accessibility.

---

## 14. Long-Term Vision

The long-term vision is to make desktop application development accessible to both humans and AI agents.

A developer should be able to start with an empty directory, describe an application, and let an AI agent build, run, debug, test and package it.

The same framework should also remain pleasant for traditional developers who prefer writing code manually.

**Forge is not an AI coding editor. It is the development runtime and platform that makes AI agents capable of building complete desktop applications.**

---

## Project Status

**Status:** Concept / Architecture Proposal

**Working name:** Forge

**Primary language:** Rust

**Frontend philosophy:** HTML + CSS + HTMX

**Backend philosophy:** Rust-first, multi-language extensibility

**Agent protocol:** MCP

**Rendering:** Operating-system WebViews

**Target platforms:** Windows, macOS, Linux, Web (future: iOS, Android)

**License:** To be decided

---

*Build applications with web standards. Power them with native code. Develop them with any AI agent.*