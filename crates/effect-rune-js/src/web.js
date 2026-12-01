// Small Web APIs Effect's HTTP client expects (docs/DESIGN.md section 6.2): `URL`,
// `URLSearchParams`, `AbortController`/`AbortSignal`. Hierarchical URLs only (http, https, file
// and the like), enough for building requests; not a full WHATWG parser. Evaluated after
// prelude.js; a runtime that has its own keeps it.
;(function (g) {
  "use strict"

  function enc(s) {
    return encodeURIComponent(s).replace(/%20/g, "+").replace(/[!'()~]/g, function (c) {
      return "%" + c.charCodeAt(0).toString(16).toUpperCase()
    })
  }
  function dec(s) {
    try {
      return decodeURIComponent(s.replace(/\+/g, " "))
    } catch {
      return s
    }
  }

  function URLSearchParams(init) {
    this._list = []
    this._url = null
    if (init === undefined || init === null) return
    if (typeof init === "string") {
      this._parse(init)
    } else if (typeof init[Symbol.iterator] === "function") {
      for (var pair of init) this._list.push([String(pair[0]), String(pair[1])])
    } else {
      for (var k of Object.keys(init)) this._list.push([k, String(init[k])])
    }
  }
  URLSearchParams.prototype = {
    _parse: function (s) {
      this._list = []
      if (s.charAt(0) === "?") s = s.slice(1)
      if (s === "") return
      for (var part of s.split("&")) {
        if (part === "") continue
        var i = part.indexOf("=")
        this._list.push(i < 0 ? [dec(part), ""] : [dec(part.slice(0, i)), dec(part.slice(i + 1))])
      }
    },
    _changed: function () {
      if (this._url !== null) {
        var s = this.toString()
        this._url._search = s === "" ? "" : "?" + s
      }
    },
    append: function (k, v) { this._list.push([String(k), String(v)]); this._changed() },
    delete: function (k) {
      this._list = this._list.filter(function (p) { return p[0] !== k })
      this._changed()
    },
    get: function (k) {
      for (var p of this._list) if (p[0] === k) return p[1]
      return null
    },
    getAll: function (k) {
      return this._list.filter(function (p) { return p[0] === k }).map(function (p) { return p[1] })
    },
    has: function (k) { return this.get(k) !== null },
    set: function (k, v) {
      var i = this._list.findIndex(function (p) { return p[0] === k })
      if (i < 0) this._list.push([String(k), String(v)])
      else {
        this._list[i] = [String(k), String(v)]
        this._list = this._list.filter(function (p, j) { return j <= i || p[0] !== k })
      }
      this._changed()
    },
    sort: function () {
      this._list.sort(function (a, b) { return a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0 })
      this._changed()
    },
    forEach: function (f, self) {
      for (var p of this._list) f.call(self, p[1], p[0], this)
    },
    keys: function () { return this._list.map(function (p) { return p[0] })[Symbol.iterator]() },
    values: function () { return this._list.map(function (p) { return p[1] })[Symbol.iterator]() },
    entries: function () { return this._list.map(function (p) { return [p[0], p[1]] })[Symbol.iterator]() },
    toString: function () {
      return this._list.map(function (p) { return enc(p[0]) + "=" + enc(p[1]) }).join("&")
    }
  }
  Object.defineProperty(URLSearchParams.prototype, "size", {
    get: function () { return this._list.length }
  })
  URLSearchParams.prototype[Symbol.iterator] = URLSearchParams.prototype.entries

  var defaultPorts = { "http:": "80", "https:": "443", "ws:": "80", "wss:": "443", "ftp:": "21" }
  var shape = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(?:\/\/(?:([^:@/]*)(?::([^@/]*))?@)?(\[[^\]]*\]|[^:/?#]*)(?::(\d*))?)?([^?#]*)(\?[^#]*)?(#.*)?$/

  function normalize(path) {
    var out = []
    for (var seg of path.split("/").slice(1)) {
      if (seg === "..") out.pop()
      else if (seg !== ".") out.push(seg)
    }
    var last = path.split("/").pop()
    if (last === "." || last === "..") out.push("")
    return "/" + out.join("/")
  }

  function URL(url, base) {
    url = String(url)
    var m = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(url) ? shape.exec(url) : null
    if (m === null) {
      if (base === undefined) throw new TypeError("Invalid URL: " + url)
      var b = base instanceof URL ? base : new URL(base)
      var rel = /^([^?#]*)(\?[^#]*)?(#.*)?$/.exec(url)
      var path = rel[1], search = rel[2], hash = rel[3]
      this._protocol = b._protocol
      this._username = b._username
      this._password = b._password
      this._hostname = b._hostname
      this._port = b._port
      if (url.slice(0, 2) === "//") return URL.call(this, b._protocol + url)
      if (path === "") {
        this._pathname = b._pathname
        this._search = search === undefined ? b._search : search === "?" ? "" : search
      } else {
        this._pathname = normalize(path.charAt(0) === "/" ? path : b._pathname.replace(/[^/]*$/, "") + path)
        this._search = search === undefined || search === "?" ? "" : search
      }
      this._hash = hash === undefined || hash === "#" ? "" : hash
    } else {
      this._protocol = m[1].toLowerCase()
      this._username = m[2] || ""
      this._password = m[3] || ""
      this._hostname = (m[4] || "").toLowerCase()
      this._port = m[5] === undefined || m[5] === defaultPorts[this._protocol] ? "" : m[5]
      var p = m[6] || ""
      this._pathname = m[4] !== undefined ? normalize(p === "" ? "/" : p) : p
      this._search = m[7] === undefined || m[7] === "?" ? "" : m[7]
      this._hash = m[8] === undefined || m[8] === "#" ? "" : m[8]
    }
    this._params = new URLSearchParams(this._search)
    this._params._url = this
  }
  function prop(name, get, set) {
    Object.defineProperty(URL.prototype, name, { get: get, set: set, enumerable: true, configurable: true })
  }
  URL.prototype = {
    toString: function () { return this.href },
    toJSON: function () { return this.href }
  }
  prop("protocol", function () { return this._protocol }, function (v) {
    v = String(v)
    this._protocol = (v.charAt(v.length - 1) === ":" ? v : v + ":").toLowerCase()
  })
  prop("username", function () { return this._username }, function (v) { this._username = String(v) })
  prop("password", function () { return this._password }, function (v) { this._password = String(v) })
  prop("hostname", function () { return this._hostname }, function (v) { this._hostname = String(v).toLowerCase() })
  prop("port", function () { return this._port }, function (v) {
    v = String(v)
    this._port = v === defaultPorts[this._protocol] ? "" : v
  })
  prop("host", function () {
    return this._hostname + (this._port === "" ? "" : ":" + this._port)
  }, function (v) {
    var i = String(v).lastIndexOf(":")
    if (i > 0 && String(v).indexOf("]", i) < 0) {
      this.hostname = String(v).slice(0, i)
      this.port = String(v).slice(i + 1)
    } else this.hostname = v
  })
  prop("origin", function () {
    return this._hostname === "" ? "null" : this._protocol + "//" + this.host
  })
  prop("pathname", function () { return this._pathname }, function (v) {
    v = String(v)
    this._pathname = v.charAt(0) === "/" ? v : "/" + v
  })
  prop("search", function () { return this._search }, function (v) {
    v = String(v)
    this._search = v === "" || v === "?" ? "" : v.charAt(0) === "?" ? v : "?" + v
    this._params._list = []
    this._params._parse(this._search)
  })
  prop("searchParams", function () { return this._params })
  prop("hash", function () { return this._hash }, function (v) {
    v = String(v)
    this._hash = v === "" || v === "#" ? "" : v.charAt(0) === "#" ? v : "#" + v
  })
  prop("href", function () {
    var auth = this._username === "" && this._password === ""
      ? ""
      : this._username + (this._password === "" ? "" : ":" + this._password) + "@"
    var authority = this._hostname !== "" || this._protocol === "file:" ? "//" + auth + this.host : ""
    return this._protocol + authority + this._pathname + this._search + this._hash
  }, function (v) {
    URL.call(this, v)
  })
  URL.canParse = function (url, base) {
    try {
      new URL(url, base)
      return true
    } catch {
      return false
    }
  }

  function AbortSignal() {
    this.aborted = false
    this.reason = undefined
    this.onabort = null
    this._listeners = []
  }
  AbortSignal.prototype = {
    addEventListener: function (type, f) { if (type === "abort") this._listeners.push(f) },
    removeEventListener: function (type, f) {
      if (type === "abort") this._listeners = this._listeners.filter(function (l) { return l !== f })
    },
    throwIfAborted: function () { if (this.aborted) throw this.reason },
    _abort: function (reason) {
      if (this.aborted) return
      this.aborted = true
      this.reason = reason === undefined ? new Error("This operation was aborted") : reason
      var event = { type: "abort", target: this }
      if (typeof this.onabort === "function") this.onabort(event)
      for (var f of this._listeners.slice()) {
        if (typeof f === "function") f.call(this, event)
        else if (f && typeof f.handleEvent === "function") f.handleEvent(event)
      }
    }
  }
  AbortSignal.abort = function (reason) {
    var s = new AbortSignal()
    s._abort(reason)
    return s
  }
  function AbortController() {
    this.signal = new AbortSignal()
  }
  AbortController.prototype.abort = function (reason) { this.signal._abort(reason) }

  g.URL = g.URL || URL
  g.URLSearchParams = g.URLSearchParams || URLSearchParams
  g.AbortSignal = g.AbortSignal || AbortSignal
  g.AbortController = g.AbortController || AbortController
})(globalThis)
