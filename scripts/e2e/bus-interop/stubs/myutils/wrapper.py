"""Stand-in for LunaTranslator's myutils.wrapper.threader: run in a daemon thread."""
import functools
import threading


def threader(func):
    @functools.wraps(func)
    def run(*args, **kwargs):
        threading.Thread(target=func, args=args, kwargs=kwargs, daemon=True).start()

    return run
