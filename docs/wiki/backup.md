# Backup and moving computers

FreeSpeak has no account. Who you are lives only on your device, as a set of **device keys**: secret codes that prove you are you. If you lose your device without a backup, that identity is gone.

A backup lets you keep your identity safe, or move it to a new computer.

## What a backup contains

A backup is one file ending in `.fsbackup`. It holds:

- Your device keys
- Your settings
- Your friends list
- Your hubs list

It does **not** hold your message history or files you downloaded, nor the files a hub you host keeps for its members.

The file is encrypted with a **passphrase** you choose. Without the passphrase, the file is useless.

## Make a backup

1. Open Settings → General.
2. Find **Backup**.
3. Press **Back up identity…**.
4. Choose a passphrase of **at least 10 characters**. A few random words work well.
5. Choose where to save the file.

Keep the file somewhere safe, like a USB stick in a drawer. Keep the passphrase somewhere else.

> **Anyone with the file and the passphrase can be you.** They could read your conversations and talk as you. Never send the file and the passphrase together.

> **The passphrase cannot be recovered.** If you forget it, nobody can open the backup, not even the FreeSpeak developers.

## Restore on a new computer

1. Install FreeSpeak on the new computer.
2. Copy your `.fsbackup` file to it.
3. Open FreeSpeak. On the first-run **Welcome** step, click **Moving from another computer? Restore a backup**.
4. Pick the file and type your passphrase.

If you already went through setup, open Settings → General → **Backup** and press **Restore from backup…** instead.

FreeSpeak replaces this device's identity with the one in the backup, then restarts.

> Restoring **replaces** the identity on this device. If this device already had its own identity, it is replaced.

## One computer at a time

Running the same identity on two computers at the same time is **not supported**. After you restore on a new computer, stop using FreeSpeak on the old one.

## Good habits

- Make a new backup after you add friends or join new hubs, so the lists stay up to date.
- Store the backup file and the passphrase in different places.
- Delete old backup files you no longer need.
