;;; elecagent-emacs.el --- Open-source circuit-as-code environment for Emacs -*- lexical-binding: t; coding: utf-8 -*-

;; Copyright (C) 2026

;; Author: Martino <martino@localhost>
;; Version: 0.1.0
;; Package-Requires: ((emacs "29.1"))
;; URL: https://github.com/martino/elecagent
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

;; elecagent-emacs turns Emacs into an electronics workbench on top of the
;; open-source `elecagent' Python toolkit (circuit-as-code, KiCad 10 output,
;; ngspice simulation, gnuplot plots, FreeCAD MCP, kicad-cli renders).
;;
;; Circuit files are plain Python:
;;
;;   (defun my-circuit ()
;;     (let ((c (elecagent:Circuit "divider")))
;;       ...))
;;
;; Actually: write the circuit in Python (elecagent.core), then:
;;
;;   M-x elecagent-build      RET circuit.py   -> .kicad_sch + BOM
;;   M-x elecagent-view       RET circuit.py   -> interactive viewer (elec-agent)
;;   M-x elecagent-render     RET circuit.py   -> schematic SVG
;;   M-x elecagent-sim        RET circuit.py   -> ngspice op point
;;   M-x elecagent-thermal    RET circuit.py   -> junction temps
;;   M-x elecagent-bom        RET circuit.py   -> CSV
;;
;; Key bindings in `elecagent-mode' (Python files defining circuits):
;;
;;   C-c C-b   build (schematic + BOM)
;;   C-c C-v   view schematic (interactive elec-agent viewer)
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
;;   (require 'elecagent-emacs)
;;   (setq elecagent-python-executable "/usr/bin/python3")
;;   (setq elecagent-python-path "/path/to/elecagent/python")
;;   (setq elecagent-ai-url "http://localhost:11434/v1/chat/completions")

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

(defgroup elecagent nil
  "Open-source circuit-as-code environment for Emacs."
  :group 'tools
  :prefix "elecagent-")

(defcustom elecagent-python-executable "python3"
  "Path to the Python 3 executable."
  :type 'string
  :group 'elecagent)

(defcustom elecagent-python-path nil
  "Directory containing the `elecagent' Python package.
When nil, `elecagent--resolve-python-path' searches common locations."
  :type '(choice (const :tag "Auto" nil) directory)
  :group 'elecagent)

(defcustom elecagent-ngspice-executable "ngspice"
  "Path to the ngspice executable."
  :type 'string
  :group 'elecagent)

(defcustom elecagent-gnuplot-program "gnuplot"
  "Path to the gnuplot executable, used for plotting."
  :type 'string
  :group 'elecagent)

(defcustom elecagent-output-directory "out"
  "Directory (relative to the circuit file) for generated artifacts."
  :type 'string
  :group 'elecagent)

(defcustom elecagent-ai-url nil
  "OpenAI-compatible chat completions URL, or nil to disable the AI bridge."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'elecagent)

(defcustom elecagent-ai-provider 'openai
  "AI provider: `openai' or `anthropic'."
  :type '(choice (const openai) (const anthropic))
  :group 'elecagent)

(defcustom elecagent-ai-api-key nil
  "API key for the AI endpoint.  Falls back to OPENAI_API_KEY / ANTHROPIC_API_KEY."
  :type '(choice (const :tag "From env" nil) string)
  :group 'elecagent)

(defcustom elecagent-freecad-mcp-url nil
  "FreeCAD MCP server URL (e.g. http://localhost:8888/mcp), or nil."
  :type '(choice (const :tag "Disabled" nil) string)
  :group 'elecagent)

(defcustom elecagent-auto-build-on-save nil
  "When non-nil, `elecagent-build' runs after saving a circuit file."
  :type 'boolean
  :group 'elecagent)

;; ---------------------------------------------------------------------------
;; Executable resolution
;; ---------------------------------------------------------------------------

(defun elecagent--resolve-executable (name)
  "Resolve executable NAME: absolute, `executable-find', or common dirs."
  (or (and (file-executable-p name) name)
      (executable-find name)
      (cl-loop for dir in '("~/.local/bin" "~/.cargo/bin" "/usr/local/bin" "/usr/bin")
               for p = (expand-file-name name dir)
               if (file-executable-p p) return p)))

(defun elecagent--python ()
  "Return the resolved Python executable."
  (or (elecagent--resolve-executable elecagent-python-executable)
      (user-error "elecagent: python3 not found")))

(defun elecagent--resolve-python-path ()
  "Return the directory containing the elecagent Python package.
This is the PARENT of the `elecagent' package dir, suitable for
`PYTHONPATH' so that `import elecagent' works."
  (or elecagent-python-path
      (cl-loop for dir in '("~/.local/lib/python3/site-packages"
                            "/usr/lib/python3/site-packages"
                            "~/Projects/tools/elecagent/python")
               for p = (expand-file-name "elecagent" dir)
               if (file-directory-p p)
               return (file-name-directory (directory-file-name p)))))

(defun elecagent--python-path-env ()
  "Return PYTHONPATH value including the elecagent package dir."
  (let ((pkg-dir (elecagent--resolve-python-path)))
    (when pkg-dir
      (concat pkg-dir
              (when-let* ((existing (getenv "PYTHONPATH")))
                (concat path-separator existing))))))

;; ---------------------------------------------------------------------------
;; Process helpers (batch-safe: fundamental-mode buffers, no compilation-mode)
;; ---------------------------------------------------------------------------

(defun elecagent--process-filter (process string)
  "Default filter: append PROCESS output STRING to its buffer."
  (with-current-buffer (process-buffer process)
    (goto-char (point-max))
    (insert string)))

(defun elecagent--run-async (program args buffer &optional sentinel env)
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
     :name (format "elecagent-%s" (file-name-nondirectory program))
     :buffer buf
     :command (append (list program) args)
     :sentinel (or sentinel #'ignore)
     :filter #'elecagent--process-filter)))

(defun elecagent--run-sync (program args &optional input timeout)
  "Run PROGRAM synchronously with ARGS, feeding INPUT if given.
Returns (exit-code . output-string)."
  (let ((buf (get-buffer-create " *elecagent-sync*")))
    (unwind-protect
        (with-current-buffer buf
          (let ((proc (apply #'start-process "elecagent-sync" buf program args))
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

(defun elecagent--cli-args (subcommand file &rest extra)
  "Build CLI args: (module-run SUBCOMMAND FILE EXTRA...)."
  (append (list "-m" "elecagent.cli" subcommand file)
          (mapcan #'list extra)))

;; ---------------------------------------------------------------------------
;; Major mode
;; ---------------------------------------------------------------------------

(defvar elecagent-mode-map
  (let ((map (make-sparse-keymap)))
    (set-keymap-parent map prog-mode-map)
    (define-key map (kbd "C-c C-b") #'elecagent-build)
    (define-key map (kbd "C-c C-v") #'elecagent-view)
    (define-key map (kbd "C-c C-r") #'elecagent-render)
    (define-key map (kbd "C-c C-s") #'elecagent-spice-generate)
    (define-key map (kbd "C-c C-p") #'elecagent-spice-run)
    (define-key map (kbd "C-c C-t") #'elecagent-thermal)
    (define-key map (kbd "C-c C-a") #'elecagent-ai-ask)
    (define-key map (kbd "C-c C-d") #'elecagent-ai-propose-edit)
    (define-key map (kbd "C-c m") #'elecagent-freecad-command)
    (define-key map (kbd "C-c TAB") #'elecagent-toggle-comment)
    map)
  "Keymap for `elecagent-mode'.")

(easy-menu-define elecagent-mode-menu elecagent-mode-map
  "Elecagent menu."
  '("Elecagent"
    ["Build" elecagent-build t]
    ["View schematic" elecagent-view t]
    ["Render schematic (SVG)" elecagent-render t]
    ["Generate SPICE" elecagent-spice-generate t]
    ["Run SPICE" elecagent-spice-run t]
    ["Thermal" elecagent-thermal t]
    "---"
    ["Ask AI" elecagent-ai-ask t]
    ["AI propose edit" elecagent-ai-propose-edit t]
    "---"
    ["FreeCAD MCP command" elecagent-freecad-command t]))

(define-derived-mode elecagent-mode python-mode "Elecagent"
  "Major mode for elecagent circuit files (Python).

\\{elecagent-mode-map}"
  (when elecagent-auto-build-on-save
    (add-hook 'after-save-hook #'elecagent--maybe-auto-build nil t)))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.py\\'" . elecagent-mode))

(defun elecagent--maybe-auto-build ()
  "Build if `elecagent-auto-build-on-save' is non-nil."
  (when (and elecagent-auto-build-on-save
             (derived-mode-p 'elecagent-mode))
    (elecagent-build)))

(defun elecagent-toggle-comment ()
  "Comment or uncomment the current line or region."
  (interactive)
  (comment-or-uncomment-region
   (if (use-region-p) (region-beginning) (line-beginning-position))
   (if (use-region-p) (region-end) (line-end-position))))

;; ---------------------------------------------------------------------------
;; CLI commands
;; ---------------------------------------------------------------------------

(defun elecagent--circuit-file ()
  "Return the current buffer's file, requiring a visited file."
  (or (buffer-file-name)
      (user-error "elecagent: buffer has no file")))

(defun elecagent--output-dir (file)
  "Return the output directory for circuit FILE."
  (let ((dir (expand-file-name elecagent-output-directory
                               (file-name-directory (expand-file-name file)))))
    (make-directory dir t)
    dir))

(defun elecagent--json-get (json-string key)
  "Extract KEY from JSON-STRING (a JSON object) as a string, or nil."
  (condition-case nil
      (let ((obj (json-parse-string json-string :object-type 'alist)))
        (when-let* ((v (cdr (assq (intern key) obj))))
          (if (stringp v) v (json-encode v))))
    (error nil)))

;;;###autoload
(defun elecagent-build (&optional file)
  "Build the circuit in FILE: .kicad_sch + CSV BOM into `elecagent-output-directory'."
  (interactive)
  (let ((file (or file (elecagent--circuit-file))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "build" file)
     "*elecagent build*"
     (lambda (proc event)
       (message "elecagent-build: %s" (string-trim event)))
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun elecagent-render (&optional file)
  "Render the circuit in FILE to schematic SVG via kicad-cli."
  (interactive)
  (let ((file (or file (elecagent--circuit-file))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "render" file)
     "*elecagent render*"
     (lambda (proc _event)
       (let ((out (with-current-buffer (process-buffer proc)
                    (buffer-substring-no-properties (point-min) (point-max)))))
         (when-let* ((svg (elecagent--json-get out "svg")))
           (find-file svg)
           (when (and (fboundp 'image-mode) (display-graphic-p))
             (image-mode)))))
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun elecagent-view (&optional file)
  "Open the circuit in FILE in the interactive schematic viewer (elec-agent).
With no FILE, prompts for a circuit file."
  (interactive)
  (let ((file (or file
                  (when-let* ((buf-file (buffer-file-name)))
                    buf-file)
                  (read-file-name "Circuit file: " nil nil t))))
    (unless file
      (user-error "elecagent: no circuit file selected"))
    (message "elecagent: launching interactive viewer for %s..." (file-name-nondirectory file))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "view" file)
     "*elecagent view*"
     (lambda (proc _event)
       (let ((out (with-current-buffer (process-buffer proc)
                    (buffer-substring-no-properties (point-min) (point-max)))))
         (if (string-match "\"ok\": true" out)
             (message "elecagent: interactive viewer opened")
           (message "elecagent view failed: %s" (string-trim out)))))
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

(defun elecagent-bom (&optional file)
  "Print the CSV BOM for the circuit in FILE."
  (interactive)
  (let ((file (or file (elecagent--circuit-file))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "bom" file)
     "*elecagent bom*"
     nil
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

;;;###autoload
(defun elecagent-sim (&optional file analysis)
  "Run ngspice on the circuit in FILE.
ANALYSIS defaults to \"op\"."
  (interactive)
  (let ((file (or file (elecagent--circuit-file)))
        (analysis (or analysis "op")))
    (elecagent--run-async
     (elecagent--python)
     (append (elecagent--cli-args "sim" file)
             (list "--analysis" analysis))
     "*elecagent sim*"
     (lambda (proc event)
       (message "elecagent-sim: %s" (string-trim event)))
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))))

(defun elecagent-spice-generate (&optional file)
  "Write the SPICE netlist for the circuit in FILE to out/."
  (interactive)
  (let ((file (or file (elecagent--circuit-file))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "sim" file)
     "*elecagent spice-gen*"
     nil
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "elecagent: SPICE netlist written; run `elecagent-sim' to simulate")))

;;;###autoload
(defun elecagent-spice-run (&optional file analysis)
  "Run SPICE analysis (ANALYSIS, default op) on FILE."
  (interactive)
  (elecagent-sim file analysis))

;;;###autoload
(defun elecagent-thermal (&optional file)
  "Run the thermal estimate for the circuit in FILE."
  (interactive)
  (let ((file (or file (elecagent--circuit-file))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "thermal" file)
     "*elecagent thermal*"
     nil
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "elecagent-thermal: see *elecagent thermal*")))

;;;###autoload
(defun elecagent-part (&optional query)
  "Search parts (local library + jlcparts) for QUERY."
  (interactive)
  (let ((query (or query (read-string "Part query: "))))
    (elecagent--run-async
     (elecagent--python)
     (elecagent--cli-args "part" query)
     "*elecagent part*"
     nil
     (when-let* ((pp (elecagent--python-path-env)))
       (list (cons "PYTHONPATH" pp))))
    (message "elecagent-part: results in *elecagent part*")))

;;;###autoload
(defun elecagent-3d-render (&optional board-file)
  "Export the built board to 3D PDF via kicad-cli and open it."
  (interactive)
  (let* ((file (or board-file
                   (car (directory-files-recursively
                         default-directory "\\.kicad_pcb\\'" nil))))
         (out (expand-file-name "board-3d.pdf"
                                (elecagent--output-dir default-directory))))
    (if (not file)
        (message "elecagent-3d: no .kicad_pcb found; build first")
      (let ((result
             (elecagent--run-sync
              (or (executable-find "kicad-cli")
                  (user-error "elecagent-3d: kicad-cli not found"))
              (list "pcb" "export" "3dpdf" "--output" out "--force" file)
              nil 120)))
        (if (and (= 0 (car result)) (file-exists-p out))
            (progn
              (elecagent--open-external out)
              (message "elecagent-3d: %s" out))
          (message "elecagent-3d: export failed: %s" (cdr result)))))))

(defun elecagent--open-external (file)
  "Open FILE with the system viewer (xdg-open/open), async."
  (let ((opener (or (executable-find "xdg-open") (executable-find "open"))))
    (if opener
        (elecagent--run-async opener (list file) "*elecagent open*")
      (find-file file))))

;; ---------------------------------------------------------------------------
;; AI bridge (OpenAI-compatible + Anthropic)
;; ---------------------------------------------------------------------------

(defun elecagent--ai-api-key ()
  "Return the AI API key from `elecagent-ai-api-key' or env."
  (or elecagent-ai-api-key
      (getenv "OPENAI_API_KEY")
      (getenv "ANTHROPIC_API_KEY")))

(defun elecagent--ai-request (prompt system)
  "Send PROMPT to the AI endpoint.
SYSTEM is the system prompt.  Returns the response text or signals."
  (unless elecagent-ai-url
    (user-error "elecagent-ai: `elecagent-ai-url' is nil (AI disabled)"))
  (let* ((url-request-method "POST")
         (url-request-extra-headers
          (append
           '(("Content-Type" . "application/json"))
           (when-let* ((key (elecagent--ai-api-key)))
             (if (eq elecagent-ai-provider 'anthropic)
                 `(("x-api-key" . ,key)
                   ("anthropic-version" . "2023-06-01"))
               `(("Authorization" . ,(format "Bearer %s" key)))))))
         (url-request-data
          (json-encode
           (if (eq elecagent-ai-provider 'anthropic)
               `(("model" . "claude-sonnet-4-5")
                 ("max_tokens" . 2048)
                 ("system" . ,system)
                 ("messages" . [((role . "user") (content . ,prompt))]))
             `(("model" . "gpt-4o")
               ("messages" . [(("role" . "system") ("content" . ,system))
                              (("role" . "user") ("content" . ,prompt))])))))
         (buf (url-retrieve-synchronously elecagent-ai-url t nil 120)))
    (unless buf
      (user-error "elecagent-ai: request failed"))
    (unwind-protect
        (with-current-buffer buf
          (goto-char (point-min))
          (when (search-forward "\r\n\r\n" nil t)
            (let* ((json (json-read))
                   (content
                    (if (eq elecagent-ai-provider 'anthropic)
                        (let ((block (aref (cdr (assq 'content json)) 0)))
                          (cdr (assq 'text block)))
                      (cdr (assq 'content
                                 (aref (cdr (assq 'choices json)) 0)))))
                  (text (if (stringp content) content
                          (json-encode content))))
              (string-trim text))))
      (kill-buffer buf))))

;;;###autoload
(defun elecagent-ai-ask (&optional question)
  "Ask the AI assistant about the current buffer/region.
QUESTION defaults to the region or buffer contents."
  (interactive)
  (let* ((content
          (if (use-region-p)
              (buffer-substring-no-properties (region-beginning) (region-end))
            (buffer-substring-no-properties (point-min) (point-max))))
         (prompt (or question
                     (read-string "Question about this circuit: "))))
    (message "elecagent-ai: asking...")
    (let ((response
           (elecagent--ai-request
            (format "Circuit context:\n```\n%s\n```\n\nQuestion: %s"
                    content prompt)
            "You are an electronics design assistant. Answer concisely.")))
      (with-current-buffer (get-buffer-create "*elecagent ai*")
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n=== Q: %s ===\n%s\n" prompt response)))
        (display-buffer (current-buffer))))))

;;;###autoload
(defun elecagent-ai-propose-edit (&optional instruction)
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
    (message "elecagent-ai: proposing edit...")
    (let ((response
           (elecagent--ai-request
            prompt
            "You are an electronics code assistant. Return only edited code.")))
      (with-current-buffer (get-buffer-create "*elecagent ai-diff*")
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

(defun elecagent--freecad-request (method params)
  "Send a JSON-RPC request to the FreeCAD MCP server.
METHOD is the RPC method, PARAMS an alist.  Returns the parsed response."
  (unless elecagent-freecad-mcp-url
    (user-error "elecagent-freecad: `elecagent-freecad-mcp-url' is nil"))
  (let* ((url-request-method "POST")
         (url-request-extra-headers '(("Content-Type" . "application/json")))
         (url-request-data
          (json-encode
           `(("jsonrpc" . "2.0")
             ("id" . 1)
             ("method" . ,method)
             ("params" . ,params))))
         (buf (url-retrieve-synchronously elecagent-freecad-mcp-url t nil 60)))
    (unless buf
      (user-error "elecagent-freecad: request failed"))
    (unwind-protect
        (with-current-buffer buf
          (goto-char (point-min))
          (when (search-forward "\r\n\r\n" nil t)
            (json-read)))
      (kill-buffer buf))))

;;;###autoload
(defun elecagent-freecad-connect (&optional url)
  "Connect to the FreeCAD MCP server at URL."
  (interactive)
  (setq elecagent-freecad-mcp-url
        (or url (read-string "FreeCAD MCP URL: "
                             "http://localhost:8888/mcp")))
  (message "elecagent-freecad: set to %s" elecagent-freecad-mcp-url))

;;;###autoload
(defun elecagent-freecad-command (&optional command)
  "Send COMMAND to the FreeCAD MCP server."
  (interactive)
  (let ((command (or command (read-string "FreeCAD MCP command: "))))
    (let ((result (elecagent--freecad-request "execute" `(("command" . ,command)))))
      (with-current-buffer (get-buffer-create "*elecagent freecad*")
        (let ((inhibit-read-only t))
          (goto-char (point-max))
          (insert (format "\n> %s\n%s\n" command (json-encode result))))
        (display-buffer (current-buffer))))))

;; ---------------------------------------------------------------------------
;; Dashboard
;; ---------------------------------------------------------------------------

;;;###autoload
(defun elecagent-dashboard ()
  "Show the elecagent workbench dashboard."
  (interactive)
  (with-current-buffer (get-buffer-create "*elecagent*")
    (let ((inhibit-read-only t))
      (erase-buffer)
      (insert
       "elecagent — open-source circuit-as-code workbench\n\n"
       "Circuit files (Python) define circuits with elecagent.core.\n"
       "Artifacts go to ./out/ (kicad_sch, csv, cir, svg, png).\n\n"
       "Key bindings (in elecagent-mode):\n"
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
       "  elecagent build|sim|bom|render|part|thermal <circuit.py>\n\n"
       "M-x commands:\n")
      (dolist (cmd '(elecagent-build elecagent-render elecagent-bom
                     elecagent-sim elecagent-spice-generate elecagent-thermal
                     elecagent-part elecagent-3d-render elecagent-ai-ask
                     elecagent-ai-propose-edit elecagent-freecad-command))
        (insert (format "  %-32s %s\n" cmd
                        (documentation cmd))))
      (goto-char (point-min))
      (button-mode 1)
      (display-buffer (current-buffer)))))

(provide 'elecagent-emacs)
;;; elecagent-emacs.el ends here