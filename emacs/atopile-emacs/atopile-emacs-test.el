;;; atopile-emacs-test.el --- Unit tests for atopile-emacs  -*- lexical-binding: t; -*-

;;; Commentary:
;; ERT tests for the atopile-emacs package.
;; Run with: emacs --batch -Q -L . -l atopile-emacs.el -l atopile-emacs-test.el -f ert-run-tests-batch-and-exit

;;; Code:

(require 'atopile-emacs)
(require 'ert)

;;; YAML parser tests

(ert-deftest atopile-test-yaml-scalar-int ()
  "Test integer coercion."
  (should (equal (atopile--yaml-scalar "42") 42))
  (should (equal (atopile--yaml-scalar "-7") -7)))

(ert-deftest atopile-test-yaml-scalar-float ()
  "Test float coercion."
  (should (equal (atopile--yaml-scalar "3.14") 3.14))
  (should (equal (atopile--yaml-scalar "0.5") 0.5)))

(ert-deftest atopile-test-yaml-scalar-bool ()
  "Test boolean coercion."
  (should (eq (atopile--yaml-scalar "true") t))
  (should (eq (atopile--yaml-scalar "yes") t))
  (should (eq (atopile--yaml-scalar "false") nil))
  (should (eq (atopile--yaml-scalar "no") nil)))

(ert-deftest atopile-test-yaml-scalar-string ()
  "Test string passthrough."
  (should (equal (atopile--yaml-scalar "hello world") "hello world"))
  (should (equal (atopile--yaml-scalar "elec/src/probe.ato:Probe") "elec/src/probe.ato:Probe")))

(ert-deftest atopile-test-parse-json-list ()
  "Test flow list parsing."
  (should (equal (atopile--parse-json-list "[a, b, c]") '("a" "b" "c")))
  (should (equal (atopile--parse-json-list "[single]") '("single")))
  (should (equal (atopile--parse-json-list "[]") '())))

(ert-deftest atopile-test-parse-yaml-obj-simple ()
  "Test simple key-value parsing."
  (with-temp-buffer
    (insert "key1: value1\nkey2: value2\n")
    (goto-char (point-min))
    (let ((result (atopile--parse-yaml-obj)))
      (should (equal (cdr (assoc "key1" result)) "value1"))
      (should (equal (cdr (assoc "key2" result)) "value2")))))

(ert-deftest atopile-test-parse-yaml-obj-nested ()
  "Test nested mapping parsing."
  (with-temp-buffer
    (insert "builds:\n  default:\n    entry: foo.ato:Bar\n")
    (goto-char (point-min))
    (let ((result (atopile--parse-yaml-obj)))
      (should (assoc "builds" result))
      (let ((builds (cdr (assoc "builds" result))))
        (should (assoc "default" builds))
        (let ((default (cdr (assoc "default" builds))))
          (should (equal (cdr (assoc "entry" default)) "foo.ato:Bar")))))))

(ert-deftest atopile-test-parse-yaml-obj-siblings ()
  "Test sibling keys at same indent."
  (with-temp-buffer
    (insert "a: 1\nb: 2\nc: 3\n")
    (goto-char (point-min))
    (let ((result (atopile--parse-yaml-obj)))
      (should (equal (cdr (assoc "a" result)) 1))
      (should (equal (cdr (assoc "b" result)) 2))
      (should (equal (cdr (assoc "c" result)) 3)))))

(ert-deftest atopile-test-parse-yaml-obj-comments ()
  "Test comment lines are skipped."
  (with-temp-buffer
    (insert "# comment\nkey: val\n")
    (goto-char (point-min))
    (let ((result (atopile--parse-yaml-obj)))
      (should (equal (cdr (assoc "key" result)) "val")))))

;;; SPICE conversion tests

(ert-deftest atopile-test-ato-to-spice-basic ()
  "Test basic .ato to SPICE conversion."
  (let ((result (atopile--ato-to-spice "Vcc net 0 DC 5\nR1 net out 10k\n")))
    (should (stringp result))
    (should (string-match-p "DC" result))
    (should (string-match-p "R1" result))))

(ert-deftest atopile-test-ato-to-spice-empty ()
  "Test empty input produces valid output."
  (let ((result (atopile--ato-to-spice "")))
    (should (stringp result))))

;;; Project structure tests

(ert-deftest atopile-test-find-config ()
  "Test config file discovery."
  ;; The probe project should have ato.yaml at root.
  (when (file-exists-p "/tmp/ato-probe/probe/ato.yaml")
    (let ((found (atopile--find-config "/tmp/ato-probe/probe")))
      (should found))))

(provide 'atopile-emacs-test)
;;; atopile-emacs-test.el ends here