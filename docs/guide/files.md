Back to the [guide index](README.md)

# Files

The Files tab moves files between the ADBoard computer (**This PC**) and an Android phone (the pane with the phone's name). You can browse both sides, upload, download, drag files from one side to the other, make folders, rename and delete. It is also where you find the screenshots and recordings that ADBoard makes.

## Contents

- [The two panes](#the-two-panes)
- [Sending files to the phone](#sending-files-to-the-phone)
- [Where screenshots and recordings land](#where-screenshots-and-recordings-land)
- [How to](#how-to)
- [Good to know](#good-to-know)

## The two panes

On a wide screen the panes are side by side; on a phone screen, **This PC** and the phone's name at the top switch between them.

- **This PC** shows the **files folder** inside the ADBoard data folder (see [where ADBoard keeps your data](../storage.md)), not the whole disk.
- **The phone's pane** shows the storage of the first ticked phone that is online, otherwise the phone you were last looking at. An iPhone has no files here: if Control drives only an iPhone, the pane asks you to tick a phone.

Both work the same way:

| Control | What it does |
|---|---|
| The path at the top | Where you are. Press a part of it to go there. **← Up one folder** is above the list. |
| Refresh (arrows) | Reads the folder again. |
| Root, Downloads, APKs, Recordings, Screenshots · sdcard, Download, DCIM, Pictures, Movies | Shortcuts to those folders. ADBoard creates the ones on the PC if they are missing. |
| Filter | Shows only names that contain what you type, in both panes. |
| Sort (Name, Newest, Largest) | The order of both lists. On a phone screen it is under **⋯** (Options). |
| New folder | Asks for a name and makes a folder inside the one you are in. |
| Upload | Pick files on the computer you are sitting at. They go into the folder you are in (Downloads if you are at the top of the PC's folder), or on to the phone. |
| A folder | Opens it. |
| A file, or its tick box | Selects it. Shift-click selects everything in between. On a phone screen, **Select files** shows the tick boxes, and pressing and holding a row selects it. |
| The **⋮** at the end of a row (or right-click) | **Send to phone** or **Save to PC**, **Download** (PC files only: saves it through your browser to your own computer), **Rename** and **Delete**. |

With something selected, a bar shows how many, with **Send to phone** or **Save to PC**, **Download**, **Delete** and a cross to clear the selection.

**Delete** always asks first and names what goes. Deleting a folder deletes everything in it, and it cannot be undone. ADBoard refuses to delete /, /sdcard or /storage themselves.

## Sending files to the phone

1. Select one or more files in **This PC** and open the folder you want on the phone's side.
2. Check **Send to:** under the panes. It names the ticked phones; open it to tick others. The list starts with the phones Control drives. If you then tick others, a line says **Not the same phones as Control** and **Use Control targets** puts Control's back. On a phone screen the list is under **⋯** (Options).
3. Press **Send to phone**. Every ticked phone that is online gets the files.

Dragging does the same: files from **This PC** to the phone's pane are sent to the ticked phones, files from the phone's pane to **This PC** are saved in the folder you have open there (Downloads if you are at the top), and files dropped from your own computer are uploaded. Folders cannot be sent; only files can.

**If a file exists** decides what happens when the name is taken: **Keep both** (the new one gets a number), **Replace** or **Skip**.

**Transfers** appears below while something runs: one line per file with its progress, speed and time left, and **Cancel**. A line that failed says why and has **Retry**.

## Where screenshots and recordings land

The **Screenshot** step of Shell Automation saves to **Screenshots**, in a folder named after the phone's serial. So does the **Save a screenshot** action of a flow macro, in folders of its own inside it if you want. **Start screen recording** records on the phone itself, in its Movies folder; **Save to PC** brings a recording here.

**APKs** also holds the Shizuku-Next release that Auto-install Shizuku downloaded.

## How to

### Put a file on a phone

1. Open Files. In **This PC**, press **Upload** to add the file (or find it if it is already there).
2. Click the file so it is selected.
3. On the phone's side open the folder you want, for example **Download**.
4. Check the phones in **Send to:**.
5. Press **Send to phone** (or drag the file across).

### Get a photo off a phone

1. On the phone's side open **DCIM** and find the picture.
2. Open its **⋮** menu and press **Save to PC**. It is copied into the PC folder you have open, or Downloads.
3. In **This PC**, open its **⋮** menu and press **Download** to save it to your own computer.

### Find a screenshot you took

1. In **This PC** press **Screenshots**.
2. Open the folder named after your phone's serial.
3. Open the picture's **⋮** menu and press **Download**.

## Good to know

- Files folder only: **This PC** cannot leave the ADBoard files folder.
- Offline phones are not used. If the open phone goes offline, its pane shows an error and the list stays empty.
- Copying files works for phones plugged into this ADBoard computer. For a phone on another computer, use ADBoard there.
- Large files: uploads are sent in pieces of 32 MB automatically. The largest file allowed is 256 MB.
- ADBoard remembers the last PC and phone folder you had open in each browser.
- Sizes are shown for files on both sides, dates only for the phone's.
