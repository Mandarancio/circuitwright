;;; elecagent-emacs-test.el --- ERT tests for elecagent-emacs  -*- lexical-binding: t; -*-

;;; Commentary:
;; Run with: emacs --batch -Q -L . -l elecagent-emacs-test.el -f ert-run-tests-batch-and-exit

;;; Code:

(require 'elecagent-emacs)
(require 'ert)
(require 'python)

(ert-deftest et-resolve-python-path-uses-setq ()
  "When `elecagent-python-path' is set, it wins over auto-search."
  (let ((elecagent-python-path "/fake/python"))
    (should (string= (elecagent--resolve-python-path) "/fake/python"))))

(ert-deftest et-python-path-env-empty-when-no-dir ()
  "When no package dir is found, PYTHONPATH env is nil."
  (let ((elecagent-python-path nil))
    (cl-letf (((symbol-function 'file-directory-p) (lambda (_) nil)))
      (should (null (elecagent--python-path-env))))))

(ert-deftest et-python-path-env-format ()
  "PYTHONPATH env includes the package parent dir when set."
  (let ((elecagent-python-path "/some/python")
        (process-environment (cl-remove-if
                              (lambda (e) (string-prefix-p "PYTHONPATH=" e))
                              process-environment)))
    (should (string= (elecagent--python-path-env) "/some/python"))))
(ert-deftest et-cli-args-shape ()
  "CLI args are (-m elecagent.cli SUB FILE EXTRA...)."
  (should (equal (elecagent--cli-args "build" "c.py")
                 '("-m" "elecagent.cli" "build" "c.py")))
  (should (equal (elecagent--cli-args "sim" "c.py" "--analysis" "op")
                 '("-m" "elecagent.cli" "sim" "c.py" "--analysis" "op"))))

(ert-deftest et-json-get-extracts-string ()
  "json-get extracts a string value from a JSON object."
  (should (string= (elecagent--json-get "{\"svg\": \"/tmp/x.svg\"}" "svg")
                   "/tmp/x.svg"))
  (should (null (elecagent--json-get "{\"a\": 1}" "missing"))))

(ert-deftest et-json-get-extracts-number ()
  "json-get encodes non-string values back to JSON."
  (should (string= (elecagent--json-get "{\"n\": 42}" "n") "42")))

(ert-deftest et-run-async-passes-env ()
  "run-async passes env vars to the child process."
  (let ((buf "*et-env*"))
    (elecagent--run-async
     "/usr/bin/env"
     '("python3" "-c" "import os; print(os.environ.get('ET_TEST_VAR', 'MISSING'))")
     buf nil '(("ET_TEST_VAR" . "hello")))
    (let ((start (float-time)))
      (while (and (get-buffer-process buf) (< (- (float-time) start) 10))
        (accept-process-output nil 0.1)))
    (sit-for 0.2)
    (should (string-match-p "hello" (with-current-buffer buf (buffer-string))))))

(ert-deftest et-commands-fboundp ()
  "All documented commands are defined."
  (dolist (cmd '(elecagent-build elecagent-render elecagent-bom elecagent-sim
                 elecagent-spice-generate elecagent-spice-run elecagent-thermal
                 elecagent-part elecagent-3d-render elecagent-ai-ask
                 elecagent-ai-propose-edit elecagent-freecad-connect
                 elecagent-freecad-command elecagent-dashboard elecagent-toggle-comment))
    (should (fboundp cmd))))

(ert-deftest et-keymap-has-bindings ()
  "Keymap has the documented bindings."
  (dolist (key '("C-c C-b" "C-c C-v" "C-c C-s" "C-c C-r" "C-c C-t"
                 "C-c C-a" "C-c C-d" "C-c m" "C-c TAB"))
    (should (lookup-key elecagent-mode-map (kbd key)))))

(provide 'elecagent-emacs-test)
;;; elecagent-emacs-test.el ends here