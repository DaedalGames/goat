  // Shared scope of observe.js, joined in direct_cdp/scripts.rs.
  var SENSITIVE_AUTOCOMPLETE = /\b(?:current-password|new-password|one-time-code|cc-number|cc-csc|cc-exp|cc-exp-month|cc-exp-year|cc-name)\b/i;
  var SENSITIVE_HINT = /(?:passw(?:or)?d|passwd|secret|otp|totp|2fa|mfa|verification[-_ ]?code|pin[-_ ]?code|cvv|cvc|card[-_ ]?num|credit[-_ ]?card|ssn|social[-_ ]?security|api[-_ ]?key|access[-_ ]?token|private[-_ ]?key|비밀\s*번호|패스워드|암호|인증\s*번호|보안\s*문자|보안\s*코드|주민\s*(?:등록\s*)?번호|카드\s*번호|유효\s*기간|간편\s*비밀\s*번호|결제\s*비밀\s*번호|계좌\s*번호|생년\s*월일|passcode|passphrase|\bpass\b|token|one[-_ ]?time[-_ ]?(?:pass)?code|security[-_ ]?code|csc|보안\s*카드|패스\s*코드|비번|密码|验证码|身份证|银行卡|パスワード|暗証番号|パスコード)/i;
  var NON_SENSITIVE_INPUT_TYPES = { checkbox: true, radio: true, button: true, submit: true, reset: true, image: true, range: true, color: true, file: true };
  var INPUT_KINDS = ["text", "password", "email", "number", "tel", "url", "search", "date", "checkbox", "radio", "range", "file"];
  var CARD_CANDIDATE_RE = /(?:^|[^0-9-])([0-9]{4}(?:[ -][0-9]{4}){3}|[0-9]{4}[ -][0-9]{6}[ -][0-9]{4,5}|[0-9]{13,19})(?![0-9]|-[0-9])/g;
  var CARD_ISSUER_RE = /^(?:4|5[1-5]|2[2-7]|3[47]|3[0689]|6[0-9]|9)/;
  var tracker = globalThis.__goat2_sensitive_tracker__ || null;
  var nativeInputValueGet = (function () {
    try {
      var d = typeof HTMLInputElement !== "undefined" ? Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value") : null;
      return d && typeof d.get === "function" ? d.get : null;
    } catch (_) { return null; }
  })();
  var nativeTextareaValueGet = (function () {
    try {
      var d = typeof HTMLTextAreaElement !== "undefined" ? Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value") : null;
      return d && typeof d.get === "function" ? d.get : null;
    } catch (_) { return null; }
  })();
  function safeReadFieldValue(el, tag) {
    try {
      if (tracker && typeof tracker.readInputValue === "function") return tracker.readInputValue(el);
      if (tag === "INPUT" && nativeInputValueGet) {
        var iv = nativeInputValueGet.call(el);
        return typeof iv === "string" ? iv : "";
      }
      if (tag === "TEXTAREA" && nativeTextareaValueGet) {
        var tv = nativeTextareaValueGet.call(el);
        return typeof tv === "string" ? tv : "";
      }
      return typeof el.value === "string" ? el.value : "";
    } catch (_) {
      return "";
    }
  }

  function passesLuhn(digits) {
    if (digits.length < 13 || digits.length > 19) return false;
    var sum = 0;
    for (var i = 0; i < digits.length; i += 1) {
      var d = digits.charCodeAt(digits.length - 1 - i) - 48;
      if (d < 0 || d > 9) return false;
      if (i % 2 === 1) {
        d *= 2;
        if (d > 9) d -= 9;
      }
      sum += d;
    }
    return sum % 10 === 0;
  }

  function containsLuhnCardNumber(raw) {
    if (!raw || typeof raw !== "string" || raw.length < 13) return false;
    CARD_CANDIDATE_RE.lastIndex = 0;
    var match;
    while ((match = CARD_CANDIDATE_RE.exec(raw)) !== null) {
      var digits = (match[1] || "").replace(/[^0-9]/g, "");
      if (CARD_ISSUER_RE.test(digits) && passesLuhn(digits)) return true;
    }
    return false;
  }

  function fieldInfo(el, style) {
    var tag = el.tagName.toUpperCase();
    var roleField = el.isContentEditable !== true && el.getAttribute("role") === "textbox";
    var isEditable = el.isContentEditable === true || roleField;
    if (tag !== "INPUT" && tag !== "TEXTAREA" && tag !== "SELECT" && !isEditable) {
      return null;
    }
    var type = tag === "INPUT" ? (el.getAttribute("type") || "text").toLowerCase() : "";
    var trackedSensitive = false;
    if (tracker && typeof tracker.isTrackedSensitive === "function") {
      try { trackedSensitive = Boolean(tracker.isTrackedSensitive(el)); } catch (_) {}
    }
    if (!trackedSensitive && tag === "INPUT" && (type === "hidden" || type === "button" || type === "submit" || type === "reset")) {
      return null;
    }
    var kind = "other";
    if (trackedSensitive) kind = "password";
    else if (tag === "TEXTAREA") kind = "textarea";
    else if (tag === "SELECT") kind = "select";
    else if (isEditable && tag !== "INPUT") kind = "contenteditable";
    else if (INPUT_KINDS.indexOf(type) >= 0) kind = type;
    var filled = false;
    var checked = undefined;
    var selected = undefined;
    if (!trackedSensitive && tag === "INPUT" && (type === "checkbox" || type === "radio")) {
      checked = Boolean(el.checked);
      filled = checked;
    } else if (!trackedSensitive && tag === "SELECT") {
      var optsList = Array.from(el.selectedOptions || []);
      selected = optsList.map(function(o) { return (o.label || o.textContent || "").trim(); }).filter(Boolean);
      filled = selected.length > 0;
    } else if (!trackedSensitive && tag === "INPUT" && type === "file") {
      filled = Boolean(el.files && el.files.length > 0);
    } else if (tag === "INPUT" || tag === "TEXTAREA") {
      filled = safeReadFieldValue(el, tag).length > 0;
    } else if (isEditable) {
      filled = ((el.textContent || "").trim().length > 0);
    }

    var rawTextSecurity = style ? (style.getPropertyValue("-webkit-text-security") || style.webkitTextSecurity || "") : "";
    var textSecurity = String(rawTextSecurity).trim().toLowerCase();
    var maskedByCss = textSecurity !== "" && textSecurity !== "none";
    var autocomplete = (tracker && typeof tracker.readAttr === "function" ? tracker.readAttr(el, "autocomplete") : el.getAttribute("autocomplete")) || "";
    var associatedLabels = allLabelTextsForInput(el, rawText);
    var hints = [
      el.getAttribute("name") || "",
      el.getAttribute("id") || "",
      el.getAttribute("aria-label") || "",
      el.getAttribute("placeholder") || "",
      el.getAttribute("title") || ""
    ].concat(associatedLabels);
    var excludedControl = !trackedSensitive && tag === "INPUT" && Boolean(NON_SENSITIVE_INPUT_TYPES[type]);
    var rawFieldValue = (tag === "INPUT" || tag === "TEXTAREA")
      ? safeReadFieldValue(el, tag)
      : (isEditable ? (el.textContent || "") : "");
    var sensitive = trackedSensitive;
    if (!sensitive && !excludedControl) {
      sensitive = type === "password" || maskedByCss || SENSITIVE_AUTOCOMPLETE.test(autocomplete);
      if (!sensitive) {
        for (var i = 0; i < hints.length; i += 1) {
          if (hints[i] && SENSITIVE_HINT.test(hints[i])) {
            sensitive = true;
            break;
          }
        }
      }
      if (!sensitive && containsLuhnCardNumber(rawFieldValue)) {
        sensitive = true;
      }
    }

    // Plain text drawn as a field is page text, unless what it is labelled with makes it a secret.
    if (roleField && !sensitive && tag !== "INPUT" && tag !== "TEXTAREA" && tag !== "SELECT") return null;
    var state = { kind: kind, filled: filled };
    if (el.required === true || el.getAttribute("aria-required") === "true") state.required = true;
    if (checked !== undefined) state.checked = checked;
    if (selected !== undefined) state.selected = selected;
    if (!sensitive && !trackedSensitive && (kind === "number" || kind === "range") && rawFieldValue.length > 0 && !containsLuhnCardNumber(rawFieldValue)) {
      state.value = rawFieldValue;
    }
    return { field: state, sensitive: sensitive };
  }

  function computeStates(el, rect, style) {
    var states = [];
    if (el.disabled === true || el.getAttribute("aria-disabled") === "true") states.push("disabled");
    if (el.checked === true || el.getAttribute("aria-checked") === "true") states.push("checked");
    if (el.getAttribute("aria-checked") === "mixed" || el.getAttribute("aria-pressed") === "mixed") states.push("mixed");
    var exp = el.getAttribute("aria-expanded");
    if (exp === "true") states.push("expanded");
    else if (exp === "false") states.push("collapsed");
    else {
      var tag = el.tagName.toUpperCase();
      var parent = tag === "SUMMARY" ? el.parentElement : null;
      var details = tag === "DETAILS" ? el : parent && parent.tagName.toUpperCase() === "DETAILS" ? parent : null;
      if (details) states.push(details.open === true ? "expanded" : "collapsed");
    }
    if (el.getAttribute("aria-pressed") === "true") states.push("pressed");
    if (el.getAttribute("aria-selected") === "true") states.push("selected");
    if (el.readOnly === true || el.hasAttribute("readonly") || el.getAttribute("aria-readonly") === "true") states.push("readonly");
    if (el.required === true || el.hasAttribute("required") || el.getAttribute("aria-required") === "true") states.push("required");
    var inv = el.getAttribute("aria-invalid");
    if (inv && inv !== "false") states.push("invalid");
    if (el.getAttribute("aria-modal") === "true") states.push("modal");
    var cur = el.getAttribute("aria-current");
    if (cur && cur !== "false") states.push("active");
    var rootNode = typeof el.getRootNode === "function" ? el.getRootNode() : frame.doc;
    if (frame.doc.activeElement === el || (rootNode && rootNode.activeElement === el)) states.push("focused");
    if (style && style.cursor === "pointer") states.push("pointer");
    if (rect.width === 0 && rect.height === 0) {
      states.push("offscreen");
    } else {
      var left = frame.x + rect.left * frame.scaleX;
      var top = frame.y + rect.top * frame.scaleY;
      var right = left + rect.width * frame.scaleX;
      var bottom = top + rect.height * frame.scaleY;
      if (right <= frame.clip.left || bottom <= frame.clip.top || left >= frame.clip.right || top >= frame.clip.bottom) {
        states.push("offscreen");
      }
    }
    return states;
  }
