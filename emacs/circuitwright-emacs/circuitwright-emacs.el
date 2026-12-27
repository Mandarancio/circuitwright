;;; circuitwright-emacs.el --- Open-source circuit-as-code environment for Emacs -*- lexical-binding: t; coding: utf-8 -*-

;; Copyright (C) 2026

;; Author: Martino <martino@localhost>
;; Version: 0.1.0
;; Package-Requires: ((emacs "29.1"))
;; URL: https://github.com/martino/circuitwright
;; Keywords: hardware, electronics, kicad, ngspice, freecad, tools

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

;; circuitwright-emacs turns Emacs into an electronics workbench on top of the
;; open-source `circuitwright' Python toolkit (circuit-as-code, KiCad 10 output,
;; ngspice simulation, gnuplot plots, FreeCAD MCP, kicad-cli renders).
;;
;; Circuit files are plain Python:
;;
;;   (defun my-circuit ()
;;     (let ((c (circuitwright:Circuit "divider")))
;;       ...))
;;
;; Actually: write the circuit in Python (circuitwright.core), then:
;;
;;   M-x circuitwright-build      RET circuit.py   -> .kicad_sch + BOM
;;   M-x circuitwright-view       RET circuit.py   -> interactive viewer (circuitwright)
;;   M-x circuitwright-render     RET circuit.py   -> schematic SVG
;;   M-x circuitwright-sim        RET circuit.py   -> ngspice op point
;;   M-x circuitwright-thermal    RET circuit.py   -> junction temps
;;   M-x circuitwright-bom        RET circuit.py   -> CSV
;;
;; Key bindings in `circuitwright-mode' (Python files defining circuits):
;;
;;   C-c C-b   build (schematic + BOM)
;;   C-c C-v   view schematic (interactive circuitwright viewer)
;;   C-c C-r   render schematic SVG
;;   C-c C-s   generate SPICE netlist
;;   C-c C-p   run SPICE (ngspice)
;;   C-c C-t   thermal estimate
;;   C-c C-a   ask the AI assistant (OpenAI-compatible / Anthropic)
;;   C-c C-d   AI: propose a diff edit
;;   C-c m     FreeCAD MCP command
;;   C-c TAB   toggle comment on region
;;
;; Configuration:
;;
;;   (require 'circuitwright-emacs)
;;   (setq circuitwright-python-executable "/usr/bin/python3")
;;   (setq circuitwright-python-path "/path/to/circuitwright/python")
;;   (setq circuitwright-ai-url "http://localhost:11434/v1/chat/completions")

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

(defgroup circuitwright nil
  "Open-source circuit-as-code environment for Emacs."
  :group 'tools
  :prefix "circuitwright-")

(defcustom circuitwright-python-executable "python3"
  "Path to the Python 3 executable."
  :type 'string
  :group 'circuitwright)

(defcustom circuitwright-python-path nil
  "Directory containing the `circuitwright' Python package.
When nil, `circuitwright--resolve-python-path' searches common locations."
  :type '(choice (const :tag "Auto" nil) directory)
  :group 'circuitwright)

(defcustom circuitwright-ngspice-executable "ngspice"
  "Path to the ngspice executable."
  :type 'string
  :group 'circuitwright)

(defcustom circuitwright-gnuplot-program "gnuplot"
  "Path to the gnuplot executable, used for plotting."
  :type 'string
  :group 'circuitwright)

(defcustom circuitwright-output-directory "out"
  "Directory (relative to the circuit file) for generated artifacts."
  :type 'string
  :group 'circuitwright)

(defcustom circuitwright-ai-url nil
  "OpenAI-compatible chat completions URL, or nil to disable the AI bridge."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'circuitwright)

(defcustom circuitwright-ai-provider 'openai
  "AI provider: `openai' or `anthropic'."
  :type '(choice (const openai) (const anthropic))
  :group 'circuitwright)

(defcustom circuitwright-ai-api-key nil
  "API key for the AI endpoint.  Falls back to OPENAI_API_KEY / ANTHROPIC_API_KEY."
  :type '(choice (const :tag "From env" nil) string)
  :group 'circuitwright)

(defcustom circuitwright-freecad-mcp-url nil
  "FreeCAD MCP server URL (e.g. http://localhost:8888/mcp), or nil."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'circuitwright)

(defcustom circuitwright-auto-build-on-save nil
  "When non-nil, `circuitwright-build' runs after saving a circuit file."
  :type 'boolean
  :group 'circuitwright)

;; ---------------------------------------------------------------------------
;; Executable resolution
;; ---------------------------------------------------------------------------

(defun circuitwright--resolve-executable (name)
  "Resolve executable NAME: absolute, `executable-find', or common dirs."
  (or (and (file-executable-p name) name)
      (executable-find name)
      (cl-loop for dir in '("~/.local/bin" "~/.cargo/bin" "/usr/local/bin" "/usr/bin")
               for p = (expand-file-name name dir)
               if (file-executable-p p) return p)))

(defun circuitwright--python ()
  "Return the resolved Python executable."
  (or (circuitwright--resolve-executable circuitwright-python-executable)
      (user-error "circuitwright: python3 not found")))

(defun circuitwright--resolve-python-path ()
  "Return the directory containing the circuitwright Python package.
This is the PARENT of the `circuitwright' package dir, suitable for
`PYTHONPATH' so that `import circuitwright' works."
  (or circuitwright-python-path
      (cl-loop for dir in '("~/.local/lib/python3/site-packages"
                            "/usr/lib/python3/site-packages"
                            "~/Projects/tools/circuitwright/python")
               for p = (expand-file-name "circuitwright" dir)
               if (file-directory-p p)
               return (file-name-directory (directory-file-name p)))))

(defun circuitwright--python-path-env ()
  "Return PYTHONPATH value including the circuitwright package dir."
  (let ((pkg-dir (circuitwright--resolve-python-path)))
    (when pkg-dir
      (concat pkg-dir
              (when-let* ((existing (getenv "PYTHONPATH")))
                (concat path-separator existing))))))

;; ---------------------------------------------------------------------------
;; Process helpers (batch-safe: fundamental-mode buffers, no compilation-mode)
;; ---------------------------------------------------------------------------

(defun circuitwright--process-filter (process string)
  "Default filter: append PROCESS output STRING to its buffer."
  (with-current-buffer (process-buffer process)
    (goto-char (point-max))
    (insert string)))

(defun circuitwright--run-async (program args buffer &optional sentinel env)
  "Run PROGRAM with ARGS in BUFFER.
SENTINEL is called on completion.  ENV is an alist of env vars,
converted to `KEY=VALUE' strings and bound in `process-environment'
so the child inherits them.  Buffer is left in `fundamental-mode'
(compilation-mode deadlocks `accept-process-output' in batch Emacs)."
  (let ((buf (get-buffer-create buffer))
        (process-environment
         (append (mapcar (lambda (pair)
                           (format "%s=%s" (car pair) (cdr pair)))
                         env)
                 process-environment)))
    (make-process
     :name (format "circuitwright-%s" (file-name-nondirectory program))
     :buffer buf
     :command (append (list program) args)
     :sentinel (or sentinel #'ignore)
     :filter #'circuitwright--process-filter)))

(defun circuitwright--run-sync (program args &optional input timeout)
  "Run PROGRAM synchronously with ARGS, feeding INPUT if given.
Returns (exit-code . output-string)."
  (let ((buf (get-buffer-create " *circuitwright-sync*")))
    (unwind-protect
        (with-current-buffer buf
          (let ((proc (apply #'start-process "circuitwright-sync" buf program args))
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

(defun circuitwright--cli-args (subcommand file &rest extra)
  "Build CLI args: (module-run SUBCOMMAND FILE EXTRA...)."
  (append (list "-m" "circuitwright.cli" subcommand file)
          (mapcan #'list extra)))

;; ---------------------------------------------------------------------------
;; Major mode
;; ---------------------------------------------------------------------------

(defvar circuitwright-mode-map
  (let ((map (make-sparse-keymap)))
    (set-keymap-parent map prog-mode-map)
    (define-key map (kbd "C-c C-b") #'circuitwright-build)
    (define-key map (kbd "C-c C-v") #'circuitwright-view)
    (define-key map (kbd "C-c C-r") #'circuitwright-render)
    (define-key map (kbd "C-c C-s") #'circuitwright-spice-generate)
    (define-key map (kbd "C-c C-p") #'circuitwright-spice-run)
    (define-key map (kbd "C-c C-t") #'circuitwright-thermal)
    (define-key map (kbd "C-c C-a") #'circuitwright-ai-ask)
    (define-key map (kbd "C-c C-d") #'circuitwright-ai-propose-edit)
    (define-key map (kbd "C-c m") #'circuitwright-freecad-command)
    (define-key map (kbd "C-c TAB") #'circuitwright-toggle-comment)
    map)
  "Keymap for `circuitwright-mode'.")

(easy-menu-define circuitwright-mode-menu circuitwright-mode-map
  "Circuitwright menu."
  '("Circuitwright"
    ["Build" circuitwright-build t]
    ["View schematic" circuitwright-view t]
    ["Render schematic (SVG)" circuitwright-render t]
    ["Generate SPICE" circuitwright-spice-generate t]
    ["Run SPICE" circuitwright-spice-run t]
    ["Thermal" circuitwright-thermal t]
    "---"
    ["Ask AI" circuitwright-ai-ask t]
    ["AI propose edit" circuitwright-ai-propose-edit t]
    "---"
    ["FreeCAD MCP command" circuitwright-freecad-command t]))

(define-derived-mode circuitwright-mode python-mode "Circuitwright"
  "Major mode for circuitwright circuit files (Python).

\\{circuitwright-mode-map}"
  (when circuitwright-auto-build-on-save
    (add-hook 'after-save-hook #'circuitwright--maybe-auto-build nil t)))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.py\\'" . circuitwright-mode))

(defun circuitwright--maybe-auto-build ()
  "Build if `circuitwright-auto-build-on-save' is non-nil."
  (when (and circuitwright-auto-build-on-save
             (derived-mode-p 'circuitwright-mode))
    (circuitwright-build)))

(defun circuitwright-toggle-comment ()
  "Comment or uncomment the current line or region."
  (interactive)
  (comment-or-uncomment-region
   (if (use-region-p) (region-beginning) (line-beginning-position))
   (if (use-region-p) (region-end) (line-end-position))))

;; ---------------------------------------------------------------------------
;; CLI commands
;; ---------------------------------------------------------------------------

(defun circuitwright--circuit-file ()
  "Return the current buffer's file, requiring a visited file."
  (or (buffer-file-name)
      (user-error "circuitwright: buffer has no file")))

(defun circuitwright--output-dir (file)
  "Return the output directory for circuit FILE."
  (let ((dir (expand-file-name circuitwright-output-directory
                               (file-name-directory (expand-file-name file)))))
    (make-directory dir t)
    dir))

(defun circuitwright--json-get (json-string key)
  "Extract KEY from JSON-STRING (a JSON object) as a string, or nil."
  (condition-case nil
      (let ((obj (json-parse-string json-string :object-type 'alist)))
        (when-let* ((v (cdr (assq (intern key) obj))))
          (if (stringp v) v (json-encode v))))
    (error nil)))

;;;###autoload
(defun circuitwright-build (&optional file)
  "Build the circuit in FILE: .kicad_sch + CSV BOM into `circuitwright-output-directory'."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "build" file)
     "*circuitwright build*"
     (lambda (proc event)
       (message "circuitwright-build: %s" (string-trim event)))
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun circuitwright-render (&optional file)
  "Render the circuit in FILE to schematic SVG via kicad-cli."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "render" file)
     "*circuitwright render*"
     (lambda (proc _event)
       (let ((out (with-current-buffer (process-buffer proc)
                    (buffer-substring-no-properties (point-min) (point-max)))))
         (when-let* ((svg (circuitwright--json-get out "svg")))
           (find-file svg)
           (when (and (fboundp 'image-mode) (display-graphic-p))
             (image-mode)))))
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun circuitwright-view (&optional file)
  "Open the circuit in FILE in the interactive schematic viewer (circuitwright).
With no FILE, prompts for a circuit file."
  (interactive)
  (let ((file (or file
                  (when-let* ((buf-file (buffer-file-name)))
                    buf-file)
                  (read-file-name "Circuit file: " nil nil t))))
    (unless file
      (user-error "circuitwright: no circuit file selected"))
    (message "circuitwright: launching interactive viewer for %s..." (file-name-nondirectory file))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "view" file)
     "*circuitwright view*"
     (lambda (proc _event)
       (let ((out (with-current-buffer (process-buffer proc)
                    (buffer-substring-no-properties (point-min) (point-max)))))
         (if (string-match "\"ok\": true" out)
             (message "circuitwright: interactive viewer opened")
           (message "circuitwright view failed: %s" (string-trim out)))))
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

(defun circuitwright-bom (&optional file)
  "Print the CSV BOM for the circuit in FILE."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "bom" file)
     "*circuitwright bom*"
     nil
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun circuitwright-sim (&optional file analysis)
  "Run ngspice on the circuit in FILE.
ANALYSIS defaults to \"op\"."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file)))
        (analysis (or analysis "op")))
    (circuitwright--run-async
     (circuitwright--python)
     (append (circuitwright--cli-args "sim" file)
             (list "--analysis" analysis))
     "*circuitwright sim*"
     (lambda (proc event)
       (message "circuitwright-sim: %s" (string-trim event)))
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

(defun circuitwright-spice-generate (&optional file)
  "Write the SPICE netlist for the circuit in FILE to out/."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "sim" file)
     "*circuitwright spice-gen*"
     nil
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "circuitwright: SPICE netlist written; run `circuitwright-sim' to simulate")))

;;;###autoload
(defun circuitwright-spice-run (&optional file analysis)
  "Run SPICE analysis (ANALYSIS, default op) on FILE."
  (interactive)
  (circuitwright-sim file analysis))

;;;###autoload
(defun circuitwright-thermal (&optional file)
  "Run the thermal estimate for the circuit in FILE."
  (interactive)
  (let ((file (or file (circuitwright--circuit-file))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "thermal" file)
     "*circuitwright thermal*"
     nil
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "circuitwright-thermal: see *circuitwright thermal*")))

;;;###autoload
(defun circuitwright-part (&optional query)
  "Search parts (local library + jlcparts) for QUERY."
  (interactive)
  (let ((query (or query (read-string "Part query: "))))
    (circuitwright--run-async
     (circuitwright--python)
     (circuitwright--cli-args "part" query)
     "*circuitwright part*"
     nil
     (when-let* ((pp (circuitwright--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "circuitwright-part: results in *circuitwright part*")))

;;;###autoload
(defun circuitwright-3d-render (&optional board-file)
  "Export the built board to 3D PDF via kicad-cli and open it."
  (interactive)
  (let* ((file (or board-file
                   (car (directory-files-recursively
                         default-directory "\\.kicad_pcb\\'" nil))))
         (out (expand-file-name "board-3d.pdf"
                                (circuitwright--output-dir default-directory))))
    (if (not file)
        (message "circuitwright-3d: no .kicad_pcb found; build first")
      (let ((result
             (circuitwright--run-sync
              (or (executable-find "kicad-cli")
                  (user-error "circuitwright-3d: kicad-cli not found"))
              (list "pcb" "export" "3dpdf" "--output" out "--force" file)
              nil 120)))
        (if (and (= 0 (car result)) (file-exists-p out))
            (progn
              (circuitwright--open-external out)
              (message "circuitwright-3d: %s" out))
          (message "circuitwright-3d: export failed: %s" (cdr result)))))))

(defun circuitwright--open-external (file)
  "Open FILE with the system viewer (xdg-open/open), async."
  (let ((opener (or (executable-find "xdg-open") (executable-find "open"))))
    (if opener
        (circuitwright--run-async opener (list file) "*circuitwright open*")
      (find-file file))))

;; ---------------------------------------------------------------------------
;; AI bridge (OpenAI-compatible + Anthropic)
;; ---------------------------------------------------------------------------

(defun circuitwright--ai-api-key ()
  "Return the AI API key from `circuitwright-ai-api-key' or env."
  (or circuitwright-ai-api-key
      (getenv "OPENAI_API_KEY")
      (getenv "ANTHROPIC_API_KEY")))

(defun circuitwright--ai-request (prompt system)
  "Send PROMPT to the AI endpoint.
SYSTEM is the system prompt.  Returns the response text or signals."
  (unless circuitwright-ai-url
    (user-error "circuitwright-ai: `circuitwright-ai-url' is nil (AI disabled)"))
  (let* ((url-request-method "POST")
         (url-request-extra-headers
          (append
           '(("Content-Type" . "application/json"))
           (when-let* ((key (circuitwright--ai-api-key)))
             (if (eq circuitwright-ai-provider 'anthropic)
                 `(("x-api-key" . ,key)
                   ("anthropic-version" . "2023-06-01"))
               `(("Authorization" . ,(format "Bearer %s" key)))))))
         (url-request-data
          (json-encode
           (if (eq circuitwright-ai-provider 'anthropic)
               `(("model" . "claude-sonnet-4-5")
                 ("max_tokens" . 2048)
                 ("system" . ,system)
                 ("messages" . [((role . "user") (content . ,prompt))]))
             `(("model" . "gpt-4o")
               ("messages" . [(("role" . "system") ("content" . ,system))
                              (("role" . "user") ("content" . ,prompt))])))))
         (buf (url-retrieve-synchronously circuitwright-ai-url t nil 120)))
    (unless buf
      (user-error "circuitwright-ai: request failed"))
    (unwind-protect
        (with-current-buffer buf
          (goto-char (point-min))
          (when (search-forward "\r\n\r\n" nil t)
            (let* ((json (json-read))
                   (content
                    (if (eq circuitwright-ai-provider 'anthropic)
                        (let ((block (aref (cdr (assq 'content json)) 0)))
                          (cdr (assq 'text block)))
                      (cdr (assq 'content
                                 (aref (cdr (assq 'choices json)) 0)))))
                  (text (if (stringp content) content
                          (json-encode content))))
              (string-trim text))))
      (kill-buffer buf))))

;;;###autoload
(defun circuitwright-ai-ask (&optional question)
  "Ask the AI assistant about the current buffer/region.
QUESTION defaults to the region or buffer contents."
  (interactive)
  (let* ((content
          (if (use-region-p)
              (buffer-substring-no-properties (region-beginning) (region-end))
            (buffer-substring-no-properties (point-min) (point-max))))
         (prompt (or question
                     (read-string "Question about this circuit: "))))
    (message "circuitwright-ai: asking...")
    (let ((response
           (circuitwright--ai-request
            (format "Circuit context:\n```\n%s\n```\n\nQuestion: %s"
                    content prompt)
            "You are an electronics design assistant. Answer concisely.")))
      (with-current-buffer (get-buffer-create "*circuitwright ai*")
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n=== Q: %s ===\n%s\n" prompt response)))
        (display-buffer (current-buffer))))))

;;;###autoload
(defun circuitwright-ai-propose-edit (&optional instruction)
  "Ask the AI to propose a diff edit for the current buffer.
INSTRUCTION defaults to a minibuffer prompt.  The result is shown in
a diff buffer for review; nothing is written automatically."
  (interactive)
  (let* ((content
          (if (use-region-p)
              (buffer-substring-no-properties (region-beginning) (region-end))
            (buffer-substring-no-properties (point-min) (point-max))))
         (instruction (or instruction
                          (read-string "AI edit instruction: ")))
         (prompt
          (format "Edit this circuit code per the instruction.\nInstruction: %s\n\nCode:\n```\n%s\n```\n\nReturn ONLY the full edited code, no explanation."
                  instruction content)))
    (message "circuitwright-ai: proposing edit...")
    (let ((response
           (circuitwright--ai-request
            prompt
            "You are an electronics code assistant. Return only edited code.")))
      (with-current-buffer (get-buffer-create "*circuitwright ai-diff*")
        (let ((inhibit-read-only t))
          (erase-buffer)
          (insert (format ";; AI proposal for %s\n;; Instruction: %s\n\n"
                          (or (buffer-file-name) "<buffer>")
                          instruction))
          (insert response))
        (diff-buffer-with-file (current-buffer))
        (display-buffer (current-buffer))))))

;; ---------------------------------------------------------------------------
;; FreeCAD MCP client
;; ---------------------------------------------------------------------------

(defun circuitwright--freecad-request (method params)
  "Send a JSON-RPC request to the FreeCAD MCP server.
METHOD is the RPC method, PARAMS an alist.  Returns the parsed response."
  (unless circuitwright-freecad-mcp-url
    (user-error "circuitwright-freecad: `circuitwright-freecad-mcp-url' is nil"))
  (let* ((url-request-method "POST")
         (url-request-extra-headers '(("Content-Type" . "application/json")))
         (url-request-data
          (json-encode
           `(("jsonrpc" . "2.0")
             ("id" . 1)
             ("method" . ,method)
             ("params" . ,params))))
         (buf (url-retrieve-synchronously circuitwright-freecad-mcp-url t nil 60)))
    (unless buf
      (user-error "circuitwright-freecad: request failed"))
    (unwind-protect
        (with-current-buffer buf
          (goto-char (point-min))
          (when (search-forward "\r\n\r\n" nil t)
            (json-read)))
      (kill-buffer buf))))

;;;###autoload
(defun circuitwright-freecad-connect (&optional url)
  "Connect to the FreeCAD MCP server at URL."
  (interactive)
  (setq circuitwright-freecad-mcp-url
        (or url (read-string "FreeCAD MCP URL: "
                             "http://localhost:8888/mcp")))
  (message "circuitwright-freecad: set to %s" circuitwright-freecad-mcp-url))

;;;###autoload
(defun circuitwright-freecad-command (&optional command)
  "Send COMMAND to the FreeCAD MCP server."
  (interactive)
  (let ((command (or command (read-string "FreeCAD MCP command: "))))
    (let ((result (circuitwright--freecad-request "execute" `(("command" . ,command)))))
      (with-current-buffer (get-buffer-create "*circuitwright freecad*")
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n> %s\n%s\n" command (json-encode result))))
        (display-buffer (current-buffer))))))

;; ---------------------------------------------------------------------------
;; Dashboard
;; ---------------------------------------------------------------------------

;;;###autoload
(defun circuitwright-dashboard ()
  "Show the circuitwright workbench dashboard."
  (interactive)
  (with-current-buffer (get-buffer-create "*circuitwright*")
    (let ((inhibit-read-only t))
      (erase-buffer)
      (insert
       "circuitwright — open-source circuit-as-code workbench\n\n"
       "Circuit files (Python) define circuits with circuitwright.core.\n"
       "Artifacts go to ./out/ (kicad_sch, csv, cir, svg, png).\n\n"
       "Key bindings (in circuitwright-mode):\n"
       "  C-c C-b  build (schematic + BOM)\n"
       "  C-c C-v  render schematic SVG\n"
       "  C-c C-s  generate SPICE netlist\n"
       "  C-c C-r  run SPICE (ngspice)\n"
       "  C-c C-t  thermal estimate\n"
       "  C-c C-a  ask AI\n"
       "  C-c C-d  AI propose edit\n"
       "  C-c m    FreeCAD MCP command\n"
       "  C-c TAB  toggle comment\n\n"
       "CLI (any editor):\n"
       "  circuitwright build|sim|bom|render|part|thermal <circuit.py>\n\n"
       "M-x commands:\n")
      (dolist (cmd '(circuitwright-build circuitwright-render circuitwright-bom
                     circuitwright-sim circuitwright-spice-generate circuitwright-thermal
                     circuitwright-part circuitwright-3d-render circuitwright-ai-ask
                     circuitwright-ai-propose-edit circuitwright-freecad-command))
        (insert (format "  %-32s %s\n" cmd
                        (documentation cmd))))
      (goto-char (point-min))
      (button-mode 1)
      (display-buffer (current-buffer)))))

(provide 'circuitwright-emacs)
;;; circuitwright-emacs.el ends here