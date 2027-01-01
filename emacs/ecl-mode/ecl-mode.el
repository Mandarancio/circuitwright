;;; ecl-mode.el --- Circuit code of circuitwright  -*- lexical-binding: t; -*-

;; Version: 0.1
;; Package-Requires: ((emacs "29.1"))
;; Keywords: languages, hardware

;;; Commentary:

;; A major mode for `.ecl' files: colours, comments and indentation.
;; Completion, definitions, renaming, problems and formatting come from the
;; language server, `circuitwright-cli lsp', by eglot:
;;
;;   (require 'ecl-mode)
;;   (add-hook 'ecl-mode-hook #'eglot-ensure)

;;; Code:

(defgroup ecl nil "Circuit code of circuitwright." :group 'languages)

(defcustom ecl-indent 4 "The columns a block is indented by." :type 'integer :safe #'integerp)

(defcustom ecl-server '("circuitwright-cli" "lsp") "The command of the language server."
  :type '(repeat string))

(defvar ecl-mode-syntax-table
  (let ((table (make-syntax-table)))
    (modify-syntax-entry ?# "<" table)
    (modify-syntax-entry ?/ ". 12b" table)
    (modify-syntax-entry ?\n "> b" table)
    (modify-syntax-entry ?_ "_" table)
    table))
;; Both kinds of comment end with the line.
(modify-syntax-entry ?# "< b" ecl-mode-syntax-table)

(defconst ecl-font-lock
  `((,(rx bol (* space) (or "circuit" "part") (+ space) (group (+ (or word ?_))))
     1 font-lock-function-name-face)
    (,(rx bol (* space)
          (group (or "import" "circuit" "part" "param" "net" "interface" "simulate" "test" "board"
                     "project" "input" "output" "bidir" "place" "route" "track" "via" "plane" "keepout" "area" "pair"
                     "match" "text" "label" "sheet" "tag" "wire" "layers" "rules"
                     "stackup" "copper" "prepreg" "core" "left" "right" "top" "bottom" "pins"
                     "footprint" "model"
                     "voltage" "current" "value" "power" "temperature" "level" "frequency" "duty" "count" "delay"
                     "run" "press" "release" "set" "drive" "open" "short" "repeat" "seed"
                     "firmware" "console" "bus" "running" "send" "when"
                     "fpga" "source" "port" "clock" "behaviour" "analog"))
          symbol-end)
     1 font-lock-keyword-face)
    (,(rx bol (* space) (group (+ (or word ?_))) (* space) "=")
     1 font-lock-variable-name-face)
    (,(rx symbol-start (group digit (* (or alnum ?. ?%)))) 1 font-lock-constant-face)))

(defun ecl-indent-line ()
  "Indent the line by the blocks it is in."
  (let ((level (save-excursion
                 (back-to-indentation)
                 (- (car (syntax-ppss))
                    (if (looking-at-p (rx (any "})"))) 1 0)))))
    (if (<= (current-column) (current-indentation))
        (indent-line-to (* ecl-indent (max 0 level)))
      (save-excursion (indent-line-to (* ecl-indent (max 0 level)))))))

;;;###autoload
(define-derived-mode ecl-mode prog-mode "ECL"
  "Circuit code of circuitwright."
  (setq-local comment-start "# "
              comment-start-skip (rx (or (+ "#") "//") (* space))
              font-lock-defaults '(ecl-font-lock)
              indent-line-function #'ecl-indent-line
              indent-tabs-mode nil))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.ecl\\'" . ecl-mode))

(defvar eglot-server-programs)
(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs (cons 'ecl-mode (lambda (&rest _) ecl-server))))

(provide 'ecl-mode)
;;; ecl-mode.el ends here
