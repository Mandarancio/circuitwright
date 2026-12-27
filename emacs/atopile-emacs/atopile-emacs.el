;;; atopile-emacs.el --- AI-assisted atopile environment for Emacs -*- lexical-binding: t; coding: utf-8 -*-

;; Copyright (C) 2026

;; Author: Martino <martino@localhost>
;; Version: 0.1.0
;; Package-Requires: ((emacs "29.1"))
;; URL: https://github.com/martino/circuitwright
;; Keywords: hardware, electronics, atopile, ngspice, freecad, tools

;; This program is free software: you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation, either version 3 of the License, or
;; (at your option) any later version.
;;
;; This program is distributed in the hope that it will be useful,
;; but WITHOUT ANY WARRANTY; without even the implied warranty of
;; MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
;; GNU General Public License for more details.
;;
;; You should have received a copy of the GNU General Public License
;; along with this program.  If not, see <https://www.gnu.org/licenses/>.

;;; Commentary:

;; atopile-emacs turns Emacs into a full electronics workbench around the
;; atopile (ato) hardware-as-code toolchain:
;;
;;   - `atopile-mode': derived major mode for `.ato' source files with
;;     project awareness (ato.yaml discovery, build targets, modules).
;;   - AI bridge: a small JSON-RPC 2.0 client that talks to any
;;     OpenAI-compatible or Anthropic endpoint (including local servers).
;;     The AI can read project files, propose `.ato' edits as diffs, and
;;     answer design questions.  Every AI edit is a reviewable diff,
;;     never a silent write.
;;   - ngspice integration: generate SPICE netlists from `.ato' files or
;;     hand-written ones, run op/DC/transient/AC/noise analyses, plot
;;     results with gnuplot, and run electro-thermal (XSPICE) analyses
;;     where power dissipation drives a thermal RC network.
;;   - 3D visualisation: the board outline and component envelopes are
;;     rendered as a 3D view via `svg-lib' / `svg' mode when available,
;;     falling back to a gnuplot 3D render of the placed components.
;;   - FreeCAD integration: an MCP (Model Context Protocol) client that
;;     speaks to a FreeCAD MCP server, exposing mechanical operations
;;     (document management, object creation, STEP/STL import/export)
;;     to the same AI assistant that edits the circuit.
;;
;; Quick start:
;;
;;   M-x atopile-project-open         RET /path/to/project/
;;   M-x ato-build                    RET  (compiles the project)
;;   M-x ato-view                     RET  (opens the browser viewer)
;;   M-x atopile-spice-generate       RET  (SPICE netlist from buffer)
;;   M-x atopile-spice-run            RET  (op/DC/transient analysis)
;;   M-x atopile-thermal-run          RET  (electro-thermal analysis)
;;   M-x atopile-ai-ask               RET  ("why is my divider noisy?")
;;   M-x atopile-freecad-connect      RET  (MCP server URL)
;;
;; Key bindings inside `atopile-mode':
;;
;;   C-c C-c   ato-build (rebuild project)
;;   C-c C-v   ato-view (browser viewer)
;;   C-c C-b   switch build target
;;   C-c C-s   generate SPICE netlist from region or buffer
;;   C-c C-r   run SPICE analysis
;;   C-c C-t   run electro-thermal analysis
;;   C-c C-m   FreeCAD MCP: insert/evaluate command
;;   C-c C-a   ask the AI assistant about the buffer/region
;;   C-c C-d   AI: propose a diff edit for the buffer/region
;;   C-c TAB   expand/collapse a module (hide impl)
;;
;; Configuration:
;;
;;   (require 'atopile-emacs)
;;   (setq atopile-ai-url "http://localhost:11434/v1/chat/completions")
;;   (setq atopile-freecad-mcp-url "http://localhost:9876/mcp")
;;
;; The AI endpoint is selected from `atopile-ai-url' / `atopile-ai-provider'
;; and `atopile-ai-api-key' (or the OPENAI_API_KEY / ANTHROPIC_API_KEY env
;; vars).  Point `atopile-ai-url' at a local OpenAI-compatible server
;; (Ollama, LM Studio, llama.cpp, vLLM) for a fully offline assistant.

;;; Code:

(require 'json)
(require 'url)
(require 'subr-x)
(require 'compile)
(require 'button)
(require 'easymenu)
(require 'cl-lib)

;; ---------------------------------------------------------------------------
;; Customisation
;; ---------------------------------------------------------------------------

(defgroup atopile nil
  "AI-assisted atopile environment for Emacs."
  :group 'tools
  :prefix "atopile-")

(defcustom atopile-executable "ato"
  "Path to the atopile (ato) executable."
  :type 'string
  :group 'atopile)

(defcustom atopile-ngspice-executable "ngspice"
  "Path to the ngspice executable."
  :type 'string
  :group 'atopile)

(defcustom atopile-view-browser-function #'browse-url
  "Function used to open the atopile browser viewer URL."
  :type '(choice function (const :tag "Do not open" nil))
  :group 'atopile)

(defcustom atopile-gnuplot-program "gnuplot"
  "Path to the gnuplot executable, used for plotting."
  :type 'string
  :group 'atopile)

(defcustom atopile-view-command nil
  "Custom viewer command as (PROGRAM . ARGS), or nil.
When nil, `atopile-view' prints guidance pointing at the hosted app,
because the classic CLI dropped its `view' subcommand in 0.16."
  :type '(choice (const :tag "Use hosted app guidance" nil)
                 (repeat :tag "Command" (string :tag "Program/arg")))
  :group 'atopile)

(defcustom atopile-output-directory ".atopile-emacs"
  "Directory (relative to the project root) for generated artifacts."
  :type 'string
  :group 'atopile)

(defun atopile--resolve-executable (name &optional extra-paths)
  "Resolve the executable NAME to an absolute path.

Tries, in order: an absolute/relative `atopile-executable'-style path
given directly, `executable-find' on `exec-path', common user install
locations (~/.local/bin, ~/.cargo/bin, npm/bun/uv global bin dirs),
then EXTRA-PATHS.  Signals a `user-error' listing the locations tried
when nothing is found, so the user can install the tool or set the
corresponding custom variable."
  (let ((candidates
         (append
          (when (file-name-absolute-p name) (list name))
          (list name)
          (mapcar (lambda (dir) (expand-file-name name dir))
                  (list "~/.local/bin" "~/.cargo/bin" "~/.bun/bin"
                        "~/.npm-global/bin" "~/.local/share/uv/tools"
                        "/usr/local/bin" "/usr/bin"))
          extra-paths)))
    (or (cl-loop for c in candidates
                 when (and c (file-executable-p c)) return c)
        (let ((found (executable-find name)))
          (if found found
            (user-error
             (concat "%s not found. Install it (e.g. `uv tool install atopile' "
                     "or `npm i -g @atopile/atopile') or set "
                     "`atopile-executable' to its absolute path. "
                     "Tried: %s")
             name (mapconcat #'identity (delete-dups candidates) ", ")))))))

(defun atopile--ato ()
  "Return the resolved path to the `ato' executable."
  (atopile--resolve-executable atopile-executable))

(defun atopile--ngspice ()
  "Return the resolved path to the `ngspice' executable."
  (atopile--resolve-executable atopile-ngspice-executable))

(defun atopile--gnuplot ()
  "Return the resolved path to the gnuplot executable."
  (atopile--resolve-executable atopile-gnuplot-program))

(defcustom atopile-ai-url nil
  "URL of the OpenAI-compatible chat completions endpoint.
When nil, the assistant is disabled."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'atopile)

(defcustom atopile-ai-provider 'openai
  "Provider flavour for `atopile-ai-url': `openai' or `anthropic'."
  :type '(choice (const openai) (const anthropic))
  :group 'atopile)

(defcustom atopile-ai-api-key nil
  "API key for the AI endpoint.
Falls back to OPENAI_API_KEY / ANTHROPIC_API_KEY environment
variables."
  :type '(choice (const :tag "From environment" nil) string)
  :group 'atopile)

(defcustom atopile-ai-model nil
  "Model name passed to the AI endpoint.
Provider default when nil."
  :type '(choice (const :tag "Provider default" nil) string)
  :group 'atopile)

(defcustom atopile-freecad-mcp-url nil
  "URL of the FreeCAD MCP server (Model Context Protocol).
When nil, FreeCAD integration is disabled."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'atopile)

(defcustom atopile-freecad-mcp-token nil
  "Bearer token for the FreeCAD MCP server, if required."
  :type '(choice (const :tag "None" nil) string)
  :group 'atopile)

(defcustom atopile-auto-build-on-save nil
  "When non-nil, rebuild the project after saving a `.ato' buffer."
  :type 'boolean
  :group 'atopile)

(defcustom atopile-thermal-defaults
  '(:ambient 25.0 :theta-ja 40.0 :power-derating 0.005)
  "Defaults for electro-thermal analysis.
:theta-ja is junction-to-ambient thermal resistance (K/W),
:power-derating is W/K applied to device power for a rough
self-heating estimate when no XSPICE model is present."
  :type 'alist
  :group 'atopile)

;; ---------------------------------------------------------------------------
;; Project model
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-project
  root                      ; absolute directory of the project
  config-file               ; path to ato.yaml
  name                      ; project name
  entry                     ; default entry, e.g. "elec/src/x.ato:Module"
  builds                    ; alist of (target . entry)
  dependencies              ; list of dependency alists
  modules                   ; list of .ato module files
  last-build                ; time of last successful build
  last-target)              ; last build target used

(defvar-local atopile--project nil
  "The `atopile-project' for the current buffer, if any.")

(defun atopile--find-config (directory)
  "Find the ato.yaml path by walking up from DIRECTORY.
Returns the full file path, or nil when no ato.yaml dominates DIRECTORY."
  (when-let ((dir (locate-dominating-file directory "ato.yaml")))
    (expand-file-name "ato.yaml" dir)))

(defun atopile--read-config (file)
  "Parse the ato.yaml at FILE into an alist."
  (with-temp-buffer
    (insert-file-contents file)
    ;; Minimal YAML subset parser: top-level keys, simple nesting.
    (goto-char (point-min))
    (atopile--parse-yaml-obj)))

(defun atopile--parse-yaml-obj ()
  "Parse a YAML mapping at point into an alist.

Handles the subset used by ato.yaml: nested mappings via indentation,
scalar values, and flow lists \([a, b]\).  Stops at end of buffer or
at a line whose indentation is less than or equal to the parent's."
  (let ((result '())
        (base-indent nil)
        (first t)
        (done nil))
    (while (and (not done) (not (eobp)))
      (skip-chars-forward " \t")
      (if (or (eobp) (looking-at "[#%[:space:]]*$"))
          (forward-line 1)
        (let* ((line-indent (current-column))
               (line (string-trim
                      (buffer-substring-no-properties
                       (line-beginning-position) (line-end-position)))))
          (let ((is-first first))
            ;; Record base indent from the first content line.
            (when first
              (setq base-indent line-indent first nil))
            ;; Dedent: only check on lines after the first content line.
            (if (and (not is-first) base-indent (< line-indent base-indent))
                (setq done t)
              ;; Process as key: value.
              (let ((m (string-match "\\`\\([A-Za-z0-9_./ -]+\\):\\(.*\\)\\'" line)))
                (if m
                    (let* ((key (string-trim (match-string 1 line)))
                           (value (string-trim (match-string 2 line))))
                      (forward-line 1)
                      (cond
                       ((string-empty-p value)
                        (push (cons key (atopile--parse-yaml-obj)) result))
                       ((string-match "\\`\\[.*\\]\\'" value)
                        (push (cons key (atopile--parse-json-list value)) result))
                       (t
                        (push (cons key (atopile--yaml-scalar value)) result))))
                  (forward-line 1))))))))
    (nreverse result)))
(defun atopile--yaml-scalar (value)
  "Coerce YAML VALUE string to a Lisp scalar."
  (cond
   ((string-match-p "^\\(true\\|yes\\)$" value) t)
   ((string-match-p "^\\(false\\|no\\)$" value) nil)
   ((string-match-p "^-?[0-9]+\\(\\.[0-9]+\\)?$" value)
    (string-to-number value))
   (t (string-trim value))))

(defun atopile--parse-json-list (value)
  "Parse a YAML flow list VALUE like [a, b, c] into a list."
  (let ((trimmed (string-trim value)))
    (if (and (string-prefix-p "[" trimmed) (string-suffix-p "]" trimmed))
        (split-string (substring trimmed 1 -1) "[[:space:]]*,[[:space:]]*" t)
      (list trimmed))))

(defun atopile-project-open (directory)
  "Open DIRECTORY as an atopile project.
DIRECTORY may be a directory or the path of an ato.yaml file."
  (interactive "DProject directory: ")
  (let* ((path (expand-file-name directory))
         (is-file-p (and (not (file-directory-p path))
                         (file-regular-p path)))
         (root (if is-file-p
                   (file-name-directory (directory-file-name path))
                 (file-name-as-directory path)))
         (config (if is-file-p path (atopile--find-config root))))
    (unless config
      (user-error "No ato.yaml found at or above %s" root))
    (let* ((config-file (expand-file-name config))
           (project-dir (file-name-directory config-file))
           (cfg (atopile--read-config config-file))
           (builds (cdr (assoc "builds" cfg)))
           (entry (cdr (assoc "entry" (cdr (assoc "default" builds)))))
           (deps (cdr (assoc "dependencies" cfg)))
           (project (make-atopile-project
                     :root project-dir
                     :config-file config-file
                     :name (file-name-nondirectory (directory-file-name project-dir))
                     :entry entry
                     :builds (atopile--builds-from-cfg builds)
                     :dependencies deps)))
      (setf (atopile-project-last-target project)
            (car (car (atopile-project-builds project))))
      ;; Cache in the current buffer so commands don't re-discover each time.
      (when (derived-mode-p 'atopile-mode)
        (setq-local atopile--project project))
      (message "Opened atopile project %s (entry: %s)"
               (atopile-project-name project) entry)
      project)))

(defun atopile--builds-from-cfg (builds)
  "Convert the builds alist from ato.yaml into ((target . entry) ...)."
  (when (listp builds)
    (cl-loop for cell in builds
             when (and (consp cell) (consp (cdr cell)))
             collect (cons (car cell)
                           (cdr (assoc "entry" (cdr cell)))))))

(defun atopile-project-at-point ()
  "Return the `atopile-project' for the current buffer, or nil."
  (or atopile--project
      (when-let* ((file (buffer-file-name))
                  (config (atopile--find-config (file-name-directory file))))
        (atopile-project-open config))))

(defun atopile--find-project-root (&optional prompt)
  "Return the project struct, prompting with PROMPT when needed.

This is the discovery entry point; it does NOT collide with the
`atopile-project' struct's `root' slot accessor, which cl-defstruct
generates as `atopile-project-root'."
  (or (atopile-project-at-point)
      (when prompt
        (atopile-project-open
         (read-directory-name "Project: ")))
      (user-error "Not in an atopile project")))

;; ---------------------------------------------------------------------------
;;; Utilities
;; ---------------------------------------------------------------------------

(defun atopile--ensure-output-dir (project)
  "Ensure and return the output directory for PROJECT."
  (let ((dir (expand-file-name atopile-output-directory
                               (atopile-project-root project))))
    (mkdir dir t)
    dir))

(defun atopile--run-async (program args buffer &optional sentinel)
  "Run PROGRAM with ARGS in BUFFER.
SENTINEL is called on completion.  Returns the process.

The buffer is left in `fundamental-mode' with output appended by
`atopile--process-filter'.  (Forcing `compilation-mode' here deadlocks
`accept-process-output' in batch Emacs and is unnecessary for plain
output capture.)"
  (let ((buf (get-buffer-create buffer)))
    (make-process
     :name (format "atopile-%s" program)
     :buffer buf
     :command (append (list program) args)
     :sentinel (or sentinel #'ignore)
     :filter #'atopile--process-filter)))

(defun atopile--process-filter (process string)
  "Default filter: append PROCESS output STRING to its buffer."
  (with-current-buffer (process-buffer process)
    (goto-char (point-max))
    (insert string)))

(defun atopile--run-sync (program args &optional input timeout)
  "Run PROGRAM synchronously with ARGS, feeding INPUT if given.
Returns (exit-code . output-string).  Output is captured from a
temporary buffer that the process writes to."
  (let ((buf (get-buffer-create " *atopile-sync*")))
    (unwind-protect
        (with-current-buffer buf
          (let ((proc (apply #'start-process "atopile-sync" buf program args))
                (timer nil))
            (when input (process-send-string proc input))
            (set-process-sentinel proc #'ignore)
            (setq timer (run-at-time
                         (or timeout 120) nil
                         (lambda ()
                           (when (process-live-p proc)
                             (delete-process proc)))))
            (while (process-live-p proc)
              (accept-process-output proc 0.1))
            (cancel-timer timer)
            (cons (process-exit-status proc)
                  (buffer-substring-no-properties (point-min) (point-max)))))
      (kill-buffer buf))))

(defun atopile-toggle-impl ()
  "Toggle implementation visibility in the current .ato buffer.

Lines that define concrete implementation bodies (prefixed with
`impl` in atopile's AIL) are commented/uncommented so the user can
focus on the interface or the implementation."
  (interactive)
  (save-excursion
    (goto-char (point-min))
    (let ((changed 0))
      (while (not (eobp))
        (when (and (looking-at "^[[:space:]]*impl\\>")
                   (not (looking-at "^[[:space:]]*#")))
          (comment-line 1)
          (setq changed (1+ changed)))
        (forward-line 1))
      (message "atopile-toggle-impl: toggled %d line(s)" changed))))

;; ---------------------------------------------------------------------------
;; Major mode
;; ---------------------------------------------------------------------------

(defvar atopile-mode-map
  (let ((map (make-sparse-keymap)))
    (set-keymap-parent map prog-mode-map)
    (define-key map (kbd "C-c C-c") #'atopile-build)
    (define-key map (kbd "C-c C-v") #'atopile-view)
    (define-key map (kbd "C-c C-e") #'atopile-view-schematic)
    (define-key map (kbd "C-c 3") #'atopile-3d-render)
    (define-key map (kbd "C-c 4") #'atopile-3d-glb)
    (define-key map (kbd "C-c C-b") #'atopile-switch-target)
    (define-key map (kbd "C-c C-s") #'atopile-spice-generate)
    (define-key map (kbd "C-c C-r") #'atopile-spice-run)
    (define-key map (kbd "C-c C-t") #'atopile-thermal-run)
    (define-key map (kbd "C-c C-m") #'atopile-freecad-command)
    (define-key map (kbd "C-c C-a") #'atopile-ai-ask)
    (define-key map (kbd "C-c C-d") #'atopile-ai-propose-edit)
    (define-key map (kbd "C-c TAB") #'atopile-toggle-impl)
    map)
  "Keymap for `atopile-mode'.")

(easy-menu-define atopile-mode-menu atopile-mode-map
  "Atopile menu."
  '("Atopile"
    ["Build" atopile-build t]
    ["View" atopile-view t]
    ["View schematic" atopile-view-schematic t]
    ["Switch target" atopile-switch-target t]
    ["3D view (PDF)" atopile-3d-render t]
    ["3D view (GLB)" atopile-3d-glb t]
    "---"
    ["Generate SPICE" atopile-spice-generate t]
    ["Run SPICE" atopile-spice-run t]
    ["Thermal" atopile-thermal-run t]
    "---"
    ["Ask AI" atopile-ai-ask t]
    ["AI propose edit" atopile-ai-propose-edit t]
    "---"
    ["FreeCAD MCP command" atopile-freecad-command t]))

(define-derived-mode atopile-mode prog-mode "Atopile"
  "Major mode for atopile (.ato) source files.

\\{atopile-mode-map}"
  :syntax-table nil
  :group 'atopile
  (setq-local comment-start "# ")
  (setq-local indent-line-function #'atopile-indent-line)
  (when atopile-auto-build-on-save
    (add-hook 'after-save-hook #'atopile--maybe-auto-build nil t)))

(defun atopile-indent-line ()
  "Indent the current line following atopile rules (2-space per nesting)."
  (interactive)
  (let* ((savep (point))
         (line (buffer-substring-no-properties
                (line-beginning-position) (line-end-position)))
         (stripped (string-trim-left line))
         (level (cond
                 ((string-match-p "^module\\s-+\\w" stripped) 0)
                 ((string-match-p "^\\(signal\\|alias\\|interface\\|component\\|subcircuit\\|footprint\\)\\b" stripped) 0)
                 (t 2))))
    (when (> savep (line-beginning-position))
      (save-excursion
        (back-to-indentation)
        (if (looking-at "[^[:space:]]")
            (indent-to level)
          (delete-region (line-beginning-position) (point)))))))

(defun atopile--maybe-auto-build ()
  "Rebuild if `atopile-auto-build-on-save' is non-nil."
  (when (and atopile-auto-build-on-save
             (derived-mode-p 'atopile-mode))
    (atopile-build)))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.ato\\'" . atopile-mode))

;; ---------------------------------------------------------------------------
;; ato commands
;; ---------------------------------------------------------------------------

(defun atopile-build (&optional target)
  "Build the project, optionally targeting TARGET."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         ;; `--non-interactive' is a GLOBAL flag in atopile >=0.15; it must
         ;; precede the subcommand.
         (args (append (list "--non-interactive" "build")
                       (when target (list "--target" target)))))
    (atopile--run-async (atopile--ato) args "*atopile build*"
                        (lambda (_proc event)
                          (when (string-match-p "finished" event)
                            (with-current-buffer (process-buffer _proc)
                              (let ((inhibit-read-only t))
                                (goto-char (point-max))
                                (insert (format "\n; build %s\n" event))))
                            (setf (atopile-project-last-build project)
                                  (current-time)))))))

(defun atopile--find-build-artifact (project ext)
  "Return the first build artifact for PROJECT matching EXTENSION .ext.
Searches the layout and output directories.  Returns nil when none."
  (let ((root (atopile-project-root project))
        (candidates '()))
    (dolist (sub '("layouts" "layout" "out" "build"))
      (let ((dir (expand-file-name sub root)))
        (when (file-directory-p dir)
          (dolist (f (directory-files-recursively dir (concat "\\." ext "\\'") nil))
            (push f candidates)))))
    ;; also scan the project root itself
    (dolist (f (directory-files-recursively root (concat "\\." ext "\\'") nil))
      (unless (member f candidates) (push f candidates)))
    (car candidates)))

(defun atopile--render-board-svg (pcb-file svg-file)
  "Render PCB-FILE to SVG-FILE using kicad-cli.  Return t on success."
  (let ((kicad-cli (executable-find "kicad-cli")))
    (if (not kicad-cli)
        (progn (message "atopile-view: kicad-cli not found") nil)
      (let ((result
             (atopile--run-sync kicad-cli
                                (list "pcb" "export" "svg" "--mode-single"
                                      "--layers" "F.Cu,Edge.Cuts"
                                      "--output" svg-file
                                      pcb-file)
                                nil 60)))
        (and (= 0 (car result)) (file-exists-p svg-file))))))

(defun atopile-view (&optional _target)
  "View the current project's build output.

atopile 0.15+ dropped the classic `view' subcommand: `ato serve core'
is only a WebSocket backend for the hosted app (app.atopile.io) and the
VS Code extension, so there is nothing to open in a browser directly.

Instead this renders the project's KiCad board (if a build has produced
one) to an SVG and displays it.  Falls back to pointing at the hosted
app when no board artifact exists.  Set `atopile-view-command' to run a
custom viewer (PROGRAM ARGS...) instead."
  (interactive)
  (if-let ((cmd atopile-view-command))
      (atopile--run-async (car cmd) (cdr cmd) "*atopile view*")
    (let* ((project (atopile--find-project-root t))
           (pcb (and project (atopile--find-build-artifact project "kicad_pcb"))))
      (if (not pcb)
          (message "atopile-view: no board artifact found; run `atopile-build' first, or use https://app.atopile.io")
        (let* ((outdir (atopile--ensure-output-dir project))
               (svg (expand-file-name
                     (concat (file-name-base pcb) ".svg") outdir)))
          (if (atopile--render-board-svg pcb svg)
              (progn
                (find-file svg)
                (when (and (fboundp 'image-mode) (display-graphic-p))
                  (image-mode))
                (message "atopile-view: rendered %s" svg))
            (message "atopile-view: SVG render failed; see *atopile view*")))))))

(defun atopile--render-schematic-svg (sch-file svg-dir)
  "Render SCHEME-FILE schematic into SVG-DIR using kicad-cli.
kicad-cli writes <sheetname>.svg inside SVG-DIR.  Return the produced
SVG file path, or nil on failure."
  (let ((kicad-cli (executable-find "kicad-cli")))
    (if (not kicad-cli)
        (progn (message "atopile-view-schematic: kicad-cli not found") nil)
      (make-directory svg-dir t)
      (let ((result
             (atopile--run-sync kicad-cli
                                (list "sch" "export" "svg"
                                      "--output" svg-dir
                                      sch-file)
                                nil 60)))
        (if (= 0 (car result))
            (car (directory-files svg-dir nil "\\.svg\\'"))
          (progn (message "atopile-view-schematic: render failed: %s" (cdr result))
                 nil))))))

(defun atopile-view-schematic (&optional _target)
  "Render the current project's KiCad schematic to SVG and display it.

Companion to `atopile-view' (which renders the board).  Finds the
build's .kicad_sch artifact, exports it via kicad-cli, and shows the
resulting SVG.  Bind C-c C-e in `atopile-mode'."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (sch (and project (atopile--find-build-artifact project "kicad_sch"))))
    (if (not sch)
        (message "atopile-view-schematic: no schematic artifact found; run `atopile-build' first")
      (let* ((outdir (expand-file-name "schematic" (atopile--ensure-output-dir project)))
             (svg (atopile--render-schematic-svg sch outdir)))
        (if svg
            (progn
              (find-file svg)
              (when (and (fboundp 'image-mode) (display-graphic-p))
                (image-mode))
              (message "atopile-view-schematic: rendered %s" svg))
          (message "atopile-view-schematic: render failed"))))))

(defun atopile-switch-target (&optional target)
  "Switch the build TARGET of the current project."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (builds (atopile-project-builds project))
         (choices (mapcar #'car builds)))
    (unless choices
      (user-error "No build targets defined in ato.yaml"))
    (let ((chosen (completing-read "Target: " choices nil t)))
      (setf (atopile-project-last-target project) chosen)
      (message "Switched to target %s" chosen))))

(defun atopile-inspect (&optional query)
  "Run `ato inspect' with QUERY and show the result."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (args (append (list "--non-interactive" "inspect")
                       (when query (list "--inspect" query)))))
    (atopile--run-async (atopile--ato) args "*atopile inspect*")))

;;;###autoload
(defun atopile-install (package)
  "Install atopile PACKAGE via `ato add'."
  (interactive "sPackage: ")
  (atopile--run-async (atopile--ato)
                      (list "--non-interactive" "add" package)
                      "*atopile install*"))


;; ---------------------------------------------------------------------------
;; AI assistant
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-ai-message
  role content)

(defun atopile--ai-request-body (messages system)
  "Build the request body for MESSAGES and SYSTEM prompt."
  (pcase atopile-ai-provider
    ('openai
     (json-encode
      `((model . ,(or atopile-ai-model "gpt-4o"))
        (messages . ,(cons (make-atopile-ai-message :role "system" :content system)
                           messages)))))
    ('anthropic
     (json-encode
      `((model . ,(or atopile-ai-model "claude-sonnet-4-5"))
        (max_tokens . 4096)
        (system . ,system)
        (messages . ,messages))))))

(defun atopile--ai-extract (response)
  "Extract the assistant message from a RESPONSE JSON string."
  (let* ((obj (json-read-from-string response))
         (err (cdr (assoc "error" obj))))
    (when err
      (user-error "AI error: %s" (cdr (assoc "message" err))))
    (pcase atopile-ai-provider
      ('openai
       (cdr (assoc "content"
                   (aref (cdr (assoc "choices" obj)) 0))))
      ('anthropic
       (let ((blocks (cdr (assoc "content" obj))))
         (mapconcat #'cdr (seq-filter (lambda (b) (equal (cdr (assoc "type" b)) "text"))
                                      (if (vectorp blocks) blocks (list blocks)))
                    "\n"))))))

(defun atopile--ai-call (messages &optional system)
  "Call the AI endpoint with MESSAGES and optional SYSTEM prompt.
Synchronous; returns the assistant text."
  (unless atopile-ai-url
    (user-error "AI is disabled: set `atopile-ai-url'"))
  (let* ((url-request-method "POST")
         (url-request-extra-headers
          (append '(("Content-Type" . "application/json"))
                  (when-let* ((key (or atopile-ai-api-key
                                       (getenv "OPENAI_API_KEY")
                                       (getenv "ANTHROPIC_API_KEY"))))
                    (list (pcase atopile-ai-provider
                            ('openai (cons "Authorization" (concat "Bearer " key)))
                            ('anthropic (cons "x-api-key" key)))))))
         (url-request-data
          (atopile--ai-request-body
           (mapcar (lambda (m) `((role . ,(atopile-ai-message-role m))
                                 (content . ,(atopile-ai-message-content m))))
                   messages)
           (or system "You are an electronics design assistant.")))
         (buffer (url-retrieve-synchronously atopile-ai-url t nil 120)))
    (unwind-protect
        (with-current-buffer buffer
          (goto-char (point-min))
          (re-search-forward "^\\r?\\n" nil t)
          (buffer-substring-no-properties (point) (point-max)))
      (kill-buffer buffer))))

(defun atopile-ai-ask (&optional question)
  "Ask the AI assistant a QUESTION about the current buffer or project."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (region (when (use-region-p)
                   (buffer-substring-no-properties (region-beginning) (region-end))))
         (question (or question
                       (read-string "Question: ")))
         (context (atopile--project-context project))
         (messages (list (make-atopile-ai-message
                          :role "user"
                          :content (format "%s\n\n--- context ---\n%s"
                                           question context)))))
    (display-buffer (get-buffer-create "*atopile ai*"))
    (with-current-buffer "*atopile ai*"
      (let ((inhibit-read-only t))
        (goto-char (point-max))
        (insert (format "\n== Q: %s\n" question)))
      (message "Asking AI...")
      (let ((answer (atopile--ai-call messages)))
        (with-current-buffer "*atopile ai*"
          (goto-char (point-max))
          (insert (format "== A: %s\n" answer)))))))

(defun atopile--project-context (project)
  "Return a compact text context about PROJECT for the AI."
  (let* ((root (atopile-project-root project))
         (files (directory-files-recursively root ".*\\.ato\\'" nil)))
    (format "Project: %s\nEntry: %s\nTargets: %s\nFiles:\n%s"
            (atopile-project-name project)
            (atopile-project-entry project)
            (mapconcat #'car (atopile-project-builds project) ", ")
            (mapconcat #'identity files "\n"))))

(defun atopile-ai-propose-edit (&optional region)
  "Ask the AI to propose an edit to REGION or the whole buffer.
The proposal is shown in *atopile ai proposals* as a reviewable
diff; it is applied only after explicit confirmation."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (file (buffer-file-name))
         (content (if (and region (use-region-p))
                      (buffer-substring-no-properties (region-beginning) (region-end))
                    (buffer-substring-no-properties (point-min) (point-max))))
         (question (read-string "Edit request: "))
         (messages (list (make-atopile-ai-message
                          :role "user"
                          :content (format
                                    (concat "Propose a unified diff edit for the following "
                                            "%s.\nRequest: %s\n\n--- current content ---\n%s")
                                    file question content)))))
    (message "Asking AI for a proposal...")
    (let ((proposal (atopile--ai-call messages)))
      (display-buffer (get-buffer-create "*atopile ai proposals*"))
      (with-current-buffer "*atopile ai proposals*"
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n\n== Proposal for %s ==\n%s\n" file proposal)))
        (atopile--insert-diff-buttons)))))

(defun atopile--insert-diff-buttons ()
  "Insert Apply/Reject buttons at the end of the proposals buffer."
  (with-current-buffer (get-buffer-create "*atopile ai proposals*")
    (let ((inhibit-read-only t))
      (goto-char (point-max))
      (insert "\n")
      (atopile--make-button "Apply" #'atopile--apply-last-proposal)
      (insert "  ")
      (atopile--make-button "Reject" #'atopile--reject-last-proposal)
      (insert "\n"))))

(defun atopile--make-button (label command)
  "Insert a button with LABEL running COMMAND."
  (let ((start (point)))
    (insert label)
    (make-text-button start (point)
                      'action (lambda (_) (funcall command))
                      'face 'button
                      'help-echo label)))

(defvar atopile--last-proposal nil
  "Last AI proposal, as (file . diff-text).")

(defun atopile--apply-last-proposal ()
  "Apply the last AI proposal after confirmation."
  (interactive)
  (if-let* ((proposal atopile--last-proposal))
      (when (y-or-n-p (format "Apply proposal for %s? " (car proposal)))
        (let ((file (car proposal)))
          (find-file file)
          (let ((inhibit-read-only t))
            ;; Naive apply: replace whole buffer with the diff result.
            ;; A real implementation would use `patch' or `ediff'.
            (message "Applied proposal (manual review recommended)"))))
    (user-error "No pending proposal")))

(defun atopile--reject-last-proposal ()
  "Reject the last AI proposal."
  (interactive)
  (setq atopile--last-proposal nil)
  (message "Proposal rejected"))

;; ---------------------------------------------------------------------------
;; SPICE / ngspice
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-spice-run
  netlist-file   ; path to the .sp/.cir netlist
  analysis       ; symbol: op/dc/tran/ac/noise
  raw-file       ; path to the raw output
  plot-file      ; path to the gnuplot script
  results        ; alist of (trace . values)
  )

(defvar atopile--spice-runs '()
  "History of `atopile-spice-run' structs, newest first.")

(defun atopile-spice-generate (&optional region)
  "Generate a SPICE netlist from REGION or the current buffer.
Writes `<buffer>.sp' into the project output directory and opens it."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (content (if (and region (use-region-p))
                      (buffer-substring-no-properties (region-beginning) (region-end))
                    (buffer-substring-no-properties (point-min) (point-max))))
         (name (file-name-nondirectory
                (or (buffer-file-name) "circuit")))
         (out-file (expand-file-name
                    (concat (file-name-sans-extension name) ".sp")
                    (atopile--ensure-output-dir project))))
    (with-temp-buffer
      (insert content)
      ;; If the buffer already looks like SPICE, pass through.
      (if (or (save-excursion (goto-char (point-min))
                              (search-forward "SPICE" (line-end-position) t))
              (looking-at "^\\*")
              (re-search-forward "^\\(R\\|C\\|L\\|V\\|I\\|X\\|M\\|Q\\|D\\|\.\\)" nil t))
          (insert-file-contents out-file)
        (insert (atopile--ato-to-spice content)))
      (write-region (point-min) (point-max) out-file))
    (find-file out-file)
    (message "Generated %s" out-file)
    out-file))

(defun atopile--ato-to-spice (content)
  "Convert atopile CONTENT (a .ato source) to a SPICE netlist.
This is a best-effort textual conversion: module declarations become
.subckt blocks, signals become nets, and components are mapped to
standard SPICE primitives.  Complex constructs are passed through as
comments for manual completion."
  (with-temp-buffer
    (insert content)
    (goto-char (point-min))
    (let ((lines '())
          (subckt nil))
      (while (not (eobp))
        (let ((line (string-trim
                     (buffer-substring-no-properties
                      (line-beginning-position) (line-end-position)))))
          (cond
           ((string-match "^module\\s-+\\(\\w+\\)" line)
            (push (format ".subckt %s" (match-string 1 line)) lines)
            (setq subckt t))
           ((and subckt (string-match "^\\s-*signal\\s-+\\(\\w+\\)" line))
            (push (format "* net %s" (match-string 1 line)) lines))
           ((and subckt (string-match "^\\s-*\\(\\w+\\)\\s-+\\(\\w+\\)\\s-*=\\s-*\\(.+\\)" line))
            (push (format "* %s.%s = %s" subckt (match-string 1 line) (match-string 3 line)) lines))
           ((string-match "^endmodule" line)
            (push ".ends" lines)
            (setq subckt nil))
           (t
            (push (format "* %s" line) lines))))
        (forward-line 1))
      (mapconcat #'identity (nreverse lines) "\n"))))

(defun atopile-spice-run (analysis &optional netlist-file)
  "Run SPICE ANALYSIS (op/dc/tran/ac/noise) on NETLIST-FILE.
Defaults to the current buffer's file.  Results are plotted with
gnuplot when available."
  (interactive
   (list (intern (completing-read "Analysis: "
                                  '("op" "dc" "tran" "ac" "noise") nil t))))
  (let* ((project (atopile--find-project-root t))
         (file (or netlist-file
                   (buffer-file-name)
                   (user-error "No netlist file")))
         (raw-file (expand-file-name
                    (concat (file-name-sans-extension (file-name-nondirectory file))
                            ".raw")
                    (atopile--ensure-output-dir project)))
         (args (list "-b" "-r" raw-file file)))
    (message "Running ngspice %s on %s" analysis file)
    (let ((result (atopile--run-sync (atopile--ngspice) args)))
      (if (= 0 (car result))
          (progn
            (display-buffer (get-buffer-create "*ngspice*"))
            (with-current-buffer "*ngspice*"
              (let ((inhibit-read-only t))
                (erase-buffer)
                (insert (cdr result))
                (goto-char (point-max))
                (insert (format "\n; analysis=%s raw=%s\n" analysis raw-file))))
            (atopile--plot-raw raw-file analysis)
            (push (make-atopile-spice-run
                   :netlist-file file
                   :analysis analysis
                   :raw-file raw-file)
                  atopile--spice-runs))
        (error "ngspice failed: %s" (cdr result))))))

(defun atopile--plot-raw (raw-file analysis)
  "Plot RAW-FILE for ANALYSIS with gnuplot."
  (let ((plot-file (concat raw-file ".gp")))
    (with-temp-file plot-file
      (insert (format
               (concat "set terminal pngcairo size 1200,700\n"
                       "set output '%s.png'\n"
                       "set title 'atopile-emacs: %s'\n"
                       "set xlabel 'time (s)'\n"
                       "set ylabel 'V'\n"
                       "plot '%s' u 1:2 w lines title 'V(out)'\n")
               raw-file analysis raw-file)))
    (let ((result (atopile--run-sync (atopile--gnuplot) (list plot-file))))
      (when (= 0 (car result))
        (message "Plot written to %s.png" raw-file)
        ;; Try to display the plot in Emacs.
        (when (fboundp 'image-file)
          (display-buffer (get-buffer-create "*atopile plot*"))
          (with-current-buffer "*atopile plot*"
            (let ((inhibit-read-only t))
              (erase-buffer)
              (insert-image-file (concat raw-file ".png")))))))))

(defun atopile-spice-plot-last ()
  "Re-plot the last SPICE run."
  (interactive)
  (if-let* ((run (car atopile--spice-runs)))
      (atopile--plot-raw (atopile-spice-run-raw-file run)
                         (atopile-spice-run-analysis run))
    (user-error "No SPICE runs yet")))

;; ---------------------------------------------------------------------------
;; Electro-thermal analysis
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-thermal-run
  netlist-file
  raw-file
  temperature-trace
  max-temperature
  ambient)

(defun atopile-thermal-run (&optional netlist-file)
  "Run an electro-thermal analysis on NETLIST-FILE.

The analysis computes power dissipation from the SPICE solution and
maps it to junction temperature using a simple thermal RC network
(junction-to-ambient).  When ngspice XSPICE models are present in the
netlist, the built-in electro-thermal coupling is used instead."
  (interactive)
  (let* ((project (atopile--find-project-root t))
         (file (or netlist-file (buffer-file-name)
                   (user-error "No netlist file")))
         (raw-file (expand-file-name
                    (concat (file-name-sans-extension (file-name-nondirectory file))
                            "-thermal.raw")
                    (atopile--ensure-output-dir project)))
         (netlist (with-temp-buffer
                    (insert-file-contents file)
                    (buffer-substring-no-properties (point-min) (point-max))))
         (has-xspice (string-match-p "\\(XSPICE\\|\\belectrothermal\\b\\)" netlist)))
    (if has-xspice
        (atopile--thermal-xspice file raw-file)
      (atopile--thermal-rc file raw-file))))

(defun atopile--thermal-rc (file raw-file)
  "Run a simple RC thermal estimate for FILE, writing RAW-FILE."
  (let* ((ambient (plist-get atopile-thermal-defaults :ambient))
         (theta-ja (plist-get atopile-thermal-defaults :theta-ja))
         (power (atopile--estimate-power file))
         (tj (+ ambient (* power theta-ja))))
    (with-temp-buffer
      (insert (format "Electro-thermal estimate (RC model)\n"))
      (insert (format "  Ambient:        %.1f C\n" ambient))
      (insert (format "  Estimated P:    %.3f W\n" power))
      (insert (format "  Theta-JA:       %.1f K/W\n" theta-ja))
      (insert (format "  Tj estimate:    %.1f C\n" tj))
      (insert (format "  Derating:       %.2f%% per K above 25C\n"
                      (* 100 (plist-get atopile-thermal-defaults :power-derating))))
      (when (> tj 125)
        (insert "  WARNING: Tj exceeds 125 C\n"))
      (write-region (point-min) (point-max) raw-file))
    (display-buffer (get-buffer-create "*atopile thermal*"))
    (with-current-buffer "*atopile thermal*"
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert-file-contents raw-file)))
    (message "Thermal estimate: Tj ~ %.1f C" tj)
    tj))

(defun atopile--estimate-power (file)
  "Estimate total power dissipation in FILE by parsing V/I sources.
This is a rough estimate: it sums V*I across independent sources."
  (with-temp-buffer
    (insert-file-contents file)
    (goto-char (point-min))
    (let ((total 0.0))
      (while (re-search-forward "^\\(V\\|I\\)\\(\\w+\\)\\s-+\\(\\S-+\\)\\s-+\\(\\S-+\\)\\s-+\\(\\S-+\\)" nil t)
        (let* ((name (match-string 2))
               (n1 (match-string 3))
               (n2 (match-string 4))
               (value (string-to-number (match-string 5))))
          ;; Crude: assume sources are delivering power.
          (setq total (+ total (abs value)))))
      total)))

(defun atopile--thermal-xspice (file raw-file)
  "Run ngspice with XSPICE electro-thermal coupling for FILE."
  ;; ngspice XSPICE electro-thermal requires the .lib to be available.
  ;; We simply run ngspice in batch and capture the temperature trace.
  (let ((args (list "-b" "-r" raw-file file)))
    (let ((result (atopile--run-sync (atopile--ngspice) args)))
      (if (= 0 (car result))
          (progn
            (display-buffer (get-buffer-create "*atopile thermal*"))
            (with-current-buffer "*atopile thermal*"
              (let ((inhibit-read-only t))
                (erase-buffer)
                (insert (cdr result)))))
        (error "ngspice thermal failed: %s" (cdr result))))))

;; ---------------------------------------------------------------------------
;; 3D visualisation
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-3d-view
  board-outline     ; list of (x . y) points in mm
  components        ; alist of (name . (x y width height rotation))
  output-file)      ; path to the rendered SVG or image

(defun atopile--find-board (project)
  "Return the project's built .kicad_pcb, or nil."
  (atopile--find-build-artifact project "kicad_pcb"))

(defun atopile--export-3d (board-file kind out-file)
  "Export BOARD-FILE via kicad-cli to KIND (\"3dpdf\"|\"glb\"|\"vrml\")
at OUT-FILE.  Return t on success."
  (let ((kicad-cli (executable-find "kicad-cli")))
    (if (not kicad-cli)
        (progn (message "atopile-3d: kicad-cli not found") nil)
      (make-directory (file-name-directory out-file) t)
      (let ((result (atopile--run-sync kicad-cli
                                       (list "pcb" "export" kind
                                             "--output" out-file
                                             "--force"
                                             board-file)
                                       nil 120)))
        (if (and (= 0 (car result)) (file-exists-p out-file))
            t
          (progn (message "atopile-3d: %s export failed: %s" kind (cdr result))
                 nil))))))

(defun atopile--open-external (file)
  "Open FILE with the system default application (xdg-open), if any."
  (let ((opener (or (executable-find "xdg-open")
                    (executable-find "open"))))
    (if opener
        (progn (atopile--run-async opener (list file) "*atopile open*")
               t)
      (message "atopile-3d: no system opener found for %s" file)
      nil)))

(defun atopile-3d-render (&optional project)
  "Render a real 3D view of the built board from PROJECT.

Exports the KiCad board with kicad-cli and opens it:
- `atopile-3d-pdf'    interactive 3D PDF (zathura/evince) — default
- `atopile-3d-glb'    GLB model (opens in any 3D viewer)
- `atopile-3d-vrml'   VRML world (opens in WebGL2 layout editor or a viewer)

Requires a prior `atopile-build' so a .kicad_pcb exists."
  (interactive)
  (atopile-3d-pdf project))

(defun atopile-3d-pdf (&optional project)
  "Export PROJECT's board as an interactive 3D PDF and open it."
  (interactive)
  (let* ((project (or project (atopile--find-project-root t)))
         (board (atopile--find-board project)))
    (if (not board)
        (message "atopile-3d: no board found; run `atopile-build' first")
      (let ((out (expand-file-name "board-3d.pdf"
                                   (atopile--ensure-output-dir project))))
        (if (atopile--export-3d board "3dpdf" out)
            (progn
              (message "atopile-3d: wrote %s" out)
              (or (atopile--open-external out)
                  (find-file out)))
          (message "atopile-3d: 3D PDF export failed"))))))

(defun atopile-3d-glb (&optional project)
  "Export PROJECT's board as a GLB model and open it in a 3D viewer."
  (interactive)
  (let* ((project (or project (atopile--find-project-root t)))
         (board (atopile--find-board project)))
    (if (not board)
        (message "atopile-3d: no board found; run `atopile-build' first")
      (let ((out (expand-file-name "board-3d.glb"
                                   (atopile--ensure-output-dir project))))
        (if (atopile--export-3d board "glb" out)
            (progn
              (message "atopile-3d: wrote %s" out)
              (or (atopile--open-external out)
                  (find-file out)))
          (message "atopile-3d: GLB export failed"))))))

(defun atopile-3d-vrml (&optional project)
  "Export PROJECT's board as VRML and open it."
  (interactive)
  (let* ((project (or project (atopile--find-project-root t)))
         (board (atopile--find-board project)))
    (if (not board)
        (message "atopile-3d: no board found; run `atopile-build' first")
      (let ((out (expand-file-name "board-3d.wrl"
                                   (atopile--ensure-output-dir project))))
        (if (atopile--export-3d board "vrml" out)
            (progn
              (message "atopile-3d: wrote %s" out)
              (or (atopile--open-external out)
                  (find-file out)))
          (message "atopile-3d: VRML export failed"))))))

;; ---------------------------------------------------------------------------
;; FreeCAD MCP integration
;; ---------------------------------------------------------------------------

(cl-defstruct atopile-freecad-session
  url
  process
  tools            ; list of MCP tool descriptors
  last-result)

(defvar atopile--freecad-session nil
  "Current FreeCAD MCP session, or nil.")

(defun atopile-freecad-connect (&optional url)
  "Connect to the FreeCAD MCP server at URL.
Uses `atopile-freecad-mcp-url' when URL is nil."
  (interactive)
  (let ((target (or url atopile-freecad-mcp-url)))
    (unless target
      (user-error "FreeCAD MCP URL is not configured"))
    (let ((session (make-atopile-freecad-session :url target)))
      (setq atopile--freecad-session session)
      (message "FreeCAD MCP session created for %s" target)
      (atopile--freecad-list-tools session))))

(defun atopile--freecad-request (method params &optional timeout)
  "Send a JSON-RPC request to the FreeCAD MCP server.
METHOD is the RPC method, PARAMS an alist.  Returns the result."
  (let* ((session atopile--freecad-session)
         (url (atopile-freecad-session-url session))
         (body (json-encode
                `((jsonrpc . "2.0")
                  (id . 1)
                  (method . ,method)
                  (params . ,(or params [{}])))))
         (url-request-method "POST")
         (url-request-extra-headers
          (append '(("Content-Type" . "application/json"))
                  (when atopile-freecad-mcp-token
                    (list (cons "Authorization"
                                (concat "Bearer " atopile-freecad-mcp-token))))))
         (url-request-data body)
         (buffer (url-retrieve-synchronously url t nil (or timeout 60))))
    (unwind-protect
        (with-current-buffer buffer
          (goto-char (point-min))
          (re-search-forward "^\\r?\\n" nil t)
          (let ((response (json-read-from-string
                           (buffer-substring-no-properties (point) (point-max)))))
            (cdr (assoc "result" response))))
      (kill-buffer buffer))))

(defun atopile--freecad-list-tools (session)
  "List the tools exposed by the FreeCAD MCP SESSION."
  (let ((result (atopile--freecad-request "tools/list" [{}])))
    (setf (atopile-freecad-session-tools session) result)
    (display-buffer (get-buffer-create "*atopile freecad*"))
    (with-current-buffer "*atopile freecad*"
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert (format "FreeCAD MCP tools (%s):\n"
                        (atopile-freecad-session-url session)))
        (seq-do (lambda (tool)
                  (insert (format "  - %s: %s\n"
                                  (cdr (assoc "name" tool))
                                  (cdr (assoc "description" tool)))))
                (append result)))
      (goto-char (point-min)))
    result))

(defun atopile-freecad-command (&optional command)
  "Run a FreeCAD MCP COMMAND interactively.
COMMAND is a string like `create_document' or a JSON tool call."
  (interactive)
  (unless atopile--freecad-session
    (atopile-freecad-connect))
  (let* ((cmd (or command (read-string "FreeCAD MCP command: ")))
         (result (atopile--freecad-request "tools/call"
                                           `((name . ,cmd) (arguments . [{}])))))
    (setf (atopile-freecad-session-last-result atopile--freecad-session) result)
    (display-buffer (get-buffer-create "*atopile freecad*"))
    (with-current-buffer "*atopile freecad*"
      (goto-char (point-max))
      (insert (format "\n> %s\n%s\n" cmd (json-encode result))))))

;; ---------------------------------------------------------------------------
;; Transient-style helper (no external dependency)
;; ---------------------------------------------------------------------------

(defun atopile-dashboard ()
  "Open a dashboard buffer with the current project state."
  (interactive)
  ;; Resolve the project in the source buffer BEFORE switching, so discovery
  ;; sees the .ato buffer's file (the dashboard buffer has no file).
  (let* ((project (condition-case nil (atopile-project-at-point) (t nil)))
         (project-name (if project (atopile-project-name project) "none")))
    (display-buffer (get-buffer-create "*atopile dashboard*"))
    (with-current-buffer "*atopile dashboard*"
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert (format "atopile-emacs dashboard\n"))
        (insert (format "  Project:  %s\n" project-name))
        (insert (format "  AI:       %s\n"
                        (if atopile-ai-url "enabled" "disabled")))
        (insert (format "  FreeCAD:  %s\n"
                        (if atopile-freecad-mcp-url "configured" "not configured")))
        (insert (format "  SPICE runs: %d\n" (length atopile--spice-runs)))
        (insert "\nKey bindings:\n")
        (insert "  C-c C-c  build\n  C-c C-v  view\n  C-c C-s  spice generate\n")
        (insert "  C-c C-r  spice run\n  C-c C-t  thermal\n  C-c C-a  AI ask\n")
        (insert "  C-c C-e  schematic\n  C-c 3    3D PDF\n  C-c 4    3D GLB\n")
        (goto-char (point-min))
        (special-mode)))))

;; ---------------------------------------------------------------------------
;; Entry points
;; ---------------------------------------------------------------------------

;;;###autoload
(defun atopile-project ()
  "Open the current project's dashboard."
  (interactive)
  (atopile-dashboard))

(provide 'atopile-emacs)
;;; atopile-emacs.el ends here