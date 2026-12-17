"""Stand-in for LunaTranslator's myutils.mimehelper (only used for file responses)."""


def query_mime(_filename):
    return "application/octet-stream"
