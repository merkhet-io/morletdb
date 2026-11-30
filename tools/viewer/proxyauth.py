"""Delegated login for Studio behind an authenticating reverse proxy (#690).

Two modes, both optional; without them Studio keeps its own loopback and access-token modes:

- ``JwtAuth``: verifies a bearer token (``Authorization: Bearer ...`` or a named cookie) against a local public key
  (PEM) or a JWKS file. Asymmetric algorithms only, expiry always required, issuer and audience when configured, and
  the scopes needed for reading and for labels. Nothing is fetched over the network.
- ``HeaderAuth``: trusts an identity header set by the proxy (for example ``X-Forwarded-User``) and an optional
  groups header. Only safe where nothing but the proxy can reach Studio, so ``viewer.py`` allows it only on a Unix
  socket or a loopback address.

Both return an ``Identity`` or raise ``AuthError`` with the HTTP status to answer (401 or 403).
"""
from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path

# Asymmetric algorithms only: an HMAC algorithm would let anyone holding the public key forge tokens, and "none" is
# never accepted.
ALGORITHMS = ("RS256", "RS384", "RS512", "PS256", "PS384", "PS512", "ES256", "ES384", "ES512", "EdDSA")


class AuthError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


@dataclass(frozen=True)
class Identity:
    user: str
    can_read: bool
    can_label: bool


def _split(values) -> set[str]:
    """Scopes or groups given as a list, or as one string separated by spaces or commas."""
    if values is None:
        return set()
    if isinstance(values, str):
        return {v for v in values.replace(",", " ").split() if v}
    if isinstance(values, (list, tuple)):
        return {str(v) for v in values if isinstance(v, (str, int)) and str(v)}
    return set()


def _claim(payload: dict, path: str):
    """A claim by name, or by a dotted path into nested objects (``realm_access.roles``)."""
    value = payload
    for part in path.split("."):
        if not isinstance(value, dict) or part not in value:
            return None
        value = value[part]
    return value


def _algorithms(key) -> list[str]:
    """The algorithms a key may verify: a token naming another family is refused before any key is used."""
    from cryptography.hazmat.primitives.asymmetric import ec, ed448, ed25519, rsa

    if isinstance(key, rsa.RSAPublicKey):
        return [a for a in ALGORITHMS if a[:2] in ("RS", "PS")]
    if isinstance(key, ec.EllipticCurvePublicKey):
        return [{256: "ES256", 384: "ES384", 521: "ES512"}.get(key.curve.key_size, "")]
    if isinstance(key, (ed25519.Ed25519PublicKey, ed448.Ed448PublicKey)):
        return ["EdDSA"]
    raise ValueError(f"unsupported key type {type(key).__name__}")


def _allowed(have: set[str], need: set[str]) -> bool:
    """Empty ``need`` means any authenticated identity; otherwise one of the listed values is enough."""
    return not need or bool(have & need)


class JwtAuth:
    def __init__(self, key_file: str, *, issuer: str | None = None, audience: str | None = None,
                 scope_claim: str = "scope", user_claim: str = "sub", read_scopes=(), label_scopes=(),
                 cookie: str | None = None, leeway_s: float = 30):
        import jwt   # PyJWT with cryptography; only needed in this mode

        self._jwt = jwt
        text = Path(key_file).read_text()
        self._keys: dict[str | None, object] = {}
        stripped = text.lstrip()
        if stripped.startswith("{"):
            try:
                jwks = jwt.PyJWKSet.from_dict(json.loads(text))
            except jwt.PyJWTError as e:
                raise ValueError(f"not a usable JWKS file: {e}") from None
            for k in jwks.keys:
                if k.algorithm_name in ("HS256", "HS384", "HS512") or k.key_type == "oct":
                    raise ValueError("the JWKS file holds a symmetric key; only public keys are accepted")
                self._keys[k.key_id] = k.key
        elif "PRIVATE KEY" in text:
            raise ValueError("the key file holds a private key; give the public key")
        elif "BEGIN CERTIFICATE" in text:
            from cryptography.x509 import load_pem_x509_certificate
            self._keys[None] = load_pem_x509_certificate(text.encode()).public_key()
        else:
            from cryptography.hazmat.primitives.serialization import load_pem_public_key
            self._keys[None] = load_pem_public_key(text.encode())
        if not self._keys:
            raise ValueError("the key file holds no key")
        self._algs = {kid: _algorithms(key) for kid, key in self._keys.items()}
        self.issuer, self.audience = issuer or None, audience or None
        self.scope_claim, self.user_claim = scope_claim, user_claim
        self.read_scopes, self.label_scopes = set(read_scopes), set(label_scopes)
        self.cookie, self.leeway = cookie, leeway_s

    def _token(self, headers, cookies) -> str:
        auth = headers.get("Authorization") or ""
        if auth[:7].lower() == "bearer ":
            return auth[7:].strip()
        if self.cookie and cookies.get(self.cookie) is not None:
            return cookies[self.cookie].value
        raise AuthError(401, "missing bearer token")

    def _key(self, token: str):
        try:
            kid = self._jwt.get_unverified_header(token).get("kid")
        except self._jwt.PyJWTError:
            raise AuthError(401, "malformed token") from None
        if kid is not None and not isinstance(kid, str):
            raise AuthError(401, "malformed token: kid must be a string")
        if kid not in self._keys:
            if len(self._keys) != 1:
                raise AuthError(401, "token signed with an unknown key")
            kid = next(iter(self._keys))
        return self._keys[kid], self._algs[kid]

    def identify(self, headers, cookies) -> Identity:
        token = self._token(headers, cookies)
        jwt = self._jwt
        key, algorithms = self._key(token)
        try:
            payload = jwt.decode(token, key, algorithms=algorithms, issuer=self.issuer,
                                 audience=self.audience, leeway=self.leeway,
                                 options={"require": ["exp"], "verify_aud": self.audience is not None})
        except jwt.ExpiredSignatureError:
            raise AuthError(401, "token expired") from None
        except jwt.PyJWTError as e:
            raise AuthError(401, f"token rejected: {e}") from None
        except (TypeError, ValueError):   # a key the token's algorithm cannot use, or a malformed signature
            raise AuthError(401, "token rejected: the signature does not match the key") from None
        user = _claim(payload, self.user_claim)
        if not isinstance(user, (str, int)) or str(user) == "":
            raise AuthError(401, f"token has no {self.user_claim!r} claim")
        scopes = _split(_claim(payload, self.scope_claim))
        return Identity(str(user), _allowed(scopes, self.read_scopes),
                        bool(self.label_scopes) and _allowed(scopes, self.label_scopes))


class HeaderAuth:
    def __init__(self, user_header: str = "X-Forwarded-User", *, groups_header: str | None = None,
                 read_groups=(), label_groups=()):
        if (read_groups or label_groups) and not groups_header:
            raise ValueError("required groups need a groups header")
        self.user_header, self.groups_header = user_header, groups_header
        self.read_groups, self.label_groups = set(read_groups), set(label_groups)

    def identify(self, headers, cookies) -> Identity:
        users = headers.get_all(self.user_header) or []
        if len(users) != 1 or not users[0].strip():
            raise AuthError(401, f"missing or repeated {self.user_header} header")
        groups = _split(headers.get(self.groups_header)) if self.groups_header else set()
        return Identity(users[0].strip(), _allowed(groups, self.read_groups),
                        bool(self.label_groups) and _allowed(groups, self.label_groups))
