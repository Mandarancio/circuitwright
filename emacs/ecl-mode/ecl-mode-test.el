;;; ecl-mode-test.el --- The mode, and eglot on a real server  -*- lexical-binding: t; -*-

;;; Commentary:
;; Needs `circuitwright-cli' on the path, or its place in the variable CIRCUITWRIGHT_CLI:
;;   cargo build -p cw-cli
;;   CIRCUITWRIGHT_CLI=…/target/debug/circuitwright-cli emacs -Q --batch -L . -l ecl-mode-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Code:

(require 'ert)
(require 'eglot)
(require 'xref)
(require 'ecl-mode)

(defconst ecl-test-main "import \"f.ecl\" as f
VCC = 5V
F1 = f.lowpass { in = VCC }
F1.out -- R9 -- GND
R9 = 1k
")
(defconst ecl-test-filter "circuit lowpass {
    input in
    output out
    R1 = 1k
    in -- R1 -- out
}
")

(ert-deftest ecl-indents-by-blocks ()
  (with-temp-buffer
    (ecl-mode)
    (insert "circuit a { # {\ninput in\nx -- (R1,\nR2)\n}\n")
    (indent-region (point-min) (point-max))
    (should (equal (buffer-string)
                   "circuit a { # {\n    input in\n    x -- (R1,\n        R2)\n}\n"))))

(ert-deftest ecl-eglot-completes-goes-and-renames ()
  (let* ((server (or (getenv "CIRCUITWRIGHT_CLI") (executable-find "circuitwright-cli")))
         (ecl-server (list server "lsp"))
         (dir (file-name-as-directory (make-temp-file "ecl" t)))
         (eglot-autoshutdown t)
         (eglot-confirm-server-edits nil)
         (project-find-functions (list (lambda (_) (cons 'transient dir)))))
    (skip-unless server)
    (unwind-protect
        (progn
          (write-region ecl-test-main nil (concat dir "main.ecl"))
          (write-region ecl-test-filter nil (concat dir "f.ecl"))
          (find-file (concat dir "main.ecl"))
          (should (eq major-mode 'ecl-mode))
          (apply #'eglot (eglot--guess-contact))
          (should (eglot-current-server))
          ;; Completion.
          (goto-char (point-max))
          (insert "x -- F1.")
          (let* ((capf (eglot-completion-at-point))
                 (found (all-completions "" (nth 2 capf))))
            (should (equal (sort (mapcar #'substring-no-properties found) #'string<)
                           '("R1" "in" "out"))))
          (delete-region (line-beginning-position) (point))
          ;; Definition.
          (goto-char (point-min))
          (search-forward "f.low")
          (let ((marker (xref-location-marker
                         (xref-item-location
                          (car (xref-backend-definitions 'eglot (xref-backend-identifier-at-point 'eglot)))))))
            (should (equal (buffer-name (marker-buffer marker)) "f.ecl"))
            (should (with-current-buffer (marker-buffer marker)
                      (goto-char marker)
                      (looking-at-p "lowpass"))))
          ;; Rename, in both files.
          (eglot-rename "rc")
          (should (string-match-p "f\\.rc {" (buffer-string)))
          (with-current-buffer (find-file-noselect (concat dir "f.ecl"))
            (should (string-match-p "circuit rc {" (buffer-string)))
            (set-buffer-modified-p nil))
          ;; Problems.
          (goto-char (point-max))
          (insert "F1.nowhere -- GND\n")
          (eglot--signal-textDocument/didChange)
          (flymake-start)
          (with-timeout (10 (ert-fail "no problem was told"))
            (while (null (flymake-diagnostics))
              (accept-process-output nil 0.1)))
          (set-buffer-modified-p nil)
          (eglot-shutdown (eglot-current-server)))
      (delete-directory dir t))))

(provide 'ecl-mode-test)
;;; ecl-mode-test.el ends here
