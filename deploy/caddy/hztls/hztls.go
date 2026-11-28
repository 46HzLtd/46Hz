// SPDX-License-Identifier: AGPL-3.0-or-later

// Package hztls is a tiny Caddy HTTP handler for 46Hz: it puts the TLS key
// exchange group of the visitor's connection (for example X25519MLKEM768, the
// hybrid post-quantum group) into the placeholder {hz.tls.group}, so that
// reverse_proxy can pass it to hz-server for the display-only /diagnosis page:
//
//	zetin.46hz.kr {
//		hz_tls_info
//		reverse_proxy 127.0.0.1:4646 {
//			header_up X-Hz-Tls-Group {hz.tls.group}
//		}
//	}
//
// Caddy's own TLS placeholders (http.request.tls.*) have no key exchange group,
// while Go's crypto/tls reports it in ConnectionState.CurveID (Go 1.25+), for
// TCP connections (HTTP/1.1, HTTP/2) and for QUIC (HTTP/3: quic-go fills
// Request.TLS from the same crypto/tls state).
//
// The handler only reads the connection state of the request it serves and
// passes the request on. It logs nothing and keeps nothing.
package hztls

import (
	"crypto/tls"
	"net/http"

	"github.com/caddyserver/caddy/v2"
	"github.com/caddyserver/caddy/v2/caddyconfig/caddyfile"
	"github.com/caddyserver/caddy/v2/caddyconfig/httpcaddyfile"
	"github.com/caddyserver/caddy/v2/modules/caddyhttp"
)

// Placeholder is the name of the placeholder the handler sets, used as
// {hz.tls.group} in a Caddyfile.
const Placeholder = "hz.tls.group"

// Directive is the Caddyfile directive of the handler.
const Directive = "hz_tls_info"

func init() {
	caddy.RegisterModule(Handler{})
	httpcaddyfile.RegisterHandlerDirective(Directive, parseCaddyfile)
	// First in the route (only Caddy's tracing comes earlier), so the
	// placeholder is set before any later directive (header, handle, route,
	// reverse_proxy) reads it, wherever reverse_proxy sits.
	httpcaddyfile.RegisterDirectiveOrder(Directive, httpcaddyfile.Before, "map")
}

// Handler sets {hz.tls.group} to the key exchange group of the request's TLS
// connection and calls the next handler. It has no options.
type Handler struct{}

// CaddyModule returns the Caddy module information.
func (Handler) CaddyModule() caddy.ModuleInfo {
	return caddy.ModuleInfo{
		ID:  "http.handlers.hz_tls_info",
		New: func() caddy.Module { return new(Handler) },
	}
}

// ServeHTTP implements caddyhttp.MiddlewareHandler.
func (Handler) ServeHTTP(w http.ResponseWriter, r *http.Request, next caddyhttp.Handler) error {
	if repl, ok := r.Context().Value(caddy.ReplacerCtxKey).(*caddy.Replacer); ok {
		repl.Set(Placeholder, GroupName(r.TLS))
	}
	return next.ServeHTTP(w, r)
}

// GroupName is the name crypto/tls gives the connection's key exchange group
// ("X25519MLKEM768", "X25519", "CurveP256", ...), or "" without TLS or when
// the group is not known (0, for example a TLS 1.2 RSA key exchange).
func GroupName(state *tls.ConnectionState) string {
	if state == nil || state.CurveID == 0 {
		return ""
	}
	return state.CurveID.String()
}

// UnmarshalCaddyfile reads the directive, which takes no arguments and no
// block:
//
//	hz_tls_info
func (h *Handler) UnmarshalCaddyfile(d *caddyfile.Dispenser) error {
	d.Next() // the directive name
	if d.NextArg() {
		return d.ArgErr()
	}
	if d.NextBlock(0) {
		return d.Errf("%s takes no block", Directive)
	}
	return nil
}

func parseCaddyfile(h httpcaddyfile.Helper) (caddyhttp.MiddlewareHandler, error) {
	handler := new(Handler)
	if err := handler.UnmarshalCaddyfile(h.Dispenser); err != nil {
		return nil, err
	}
	return handler, nil
}

// Interface guards.
var (
	_ caddyhttp.MiddlewareHandler = (*Handler)(nil)
	_ caddyfile.Unmarshaler       = (*Handler)(nil)
)
