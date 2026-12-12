"""Local fixture failures and assertions; no device enumeration."""

class Failure(RuntimeError):
    pass

class Pending(Failure):
    pass

def require(condition, reason):
    if not condition:
        raise Failure(reason)
