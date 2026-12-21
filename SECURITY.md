# Security

Parachute drives real apps on your machine. Please report security problems privately through GitHub's "Report a vulnerability" button on this repository, not in a public issue.

Things we treat as security bugs:

- A risky action (purchase, payment, message, call, deletion, system-changing command) that runs without the user's approval.
- Text from a web page or app that makes the agent act against the user's task (prompt injection) and gets past the policy.
- Password field contents reaching the model or the logs.
