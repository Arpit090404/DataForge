use super::{files_error, invalid_path, Result};
use crate::AppError;
use rusqlite::{Connection, MAIN_DB};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    mem::{offset_of, size_of, MaybeUninit},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, Prefix},
    ptr::{copy_nonoverlapping, null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FileRenameInformation, NtCreateFile, NtSetInformationFile, FILE_CREATE,
            FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
            FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT,
        },
    },
    Win32::{
        Foundation::{
            GetLastError, RtlNtStatusToDosError, HANDLE, OBJ_CASE_INSENSITIVE, UNICODE_STRING,
        },
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        Storage::FileSystem::*,
        System::IO::IO_STATUS_BLOCK,
    },
};

const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
const REPARSE: u32 = FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub volume: u64,
    pub file: [u8; 16],
    pub created: i64,
}

pub(super) struct Metadata {
    pub identity: Identity,
    pub changed: i64,
    pub written: i64,
    pub directory: bool,
    pub size: u64,
}

pub(super) fn io_error(raw: i32) -> AppError {
    match raw {
        2 | 3 | 303 => files_error("stale_entry"),
        5 | 32 | 33 | 65 => files_error("access_denied"),
        80 | 183 => files_error("already_exists"),
        145 => files_error("directory_not_empty"),
        _ => files_error("filesystem_error"),
    }
}

fn last_error() -> AppError {
    io_error(unsafe { GetLastError() } as i32)
}

fn query<T: Default>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Result<T> {
    let mut info = T::default();
    // Each caller pairs the requested class with its corresponding Windows struct.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            class,
            (&mut info as *mut T).cast(),
            size_of::<T>() as u32,
        )
    };
    if ok == 0 {
        Err(last_error())
    } else {
        Ok(info)
    }
}

pub(super) fn attributes(file: &File) -> Result<u32> {
    Ok(query::<FILE_ATTRIBUTE_TAG_INFO>(file, FileAttributeTagInfo)?.FileAttributes)
}

pub(super) fn metadata(file: &File) -> Result<Metadata> {
    let basic: FILE_BASIC_INFO = query(file, FileBasicInfo)?;
    if basic.FileAttributes & REPARSE != 0 {
        return Err(files_error("reparse_point"));
    }
    let standard: FILE_STANDARD_INFO = query(file, FileStandardInfo)?;
    if standard.DeletePending {
        return Err(files_error("stale_entry"));
    }
    if !standard.Directory && standard.NumberOfLinks != 1 {
        return Err(files_error("hard_link"));
    }
    let id: FILE_ID_INFO = query(file, FileIdInfo)?;
    Ok(Metadata {
        identity: Identity {
            volume: id.VolumeSerialNumber,
            file: id.FileId.Identifier,
            created: basic.CreationTime,
        },
        changed: basic.ChangeTime,
        written: basic.LastWriteTime,
        directory: standard.Directory,
        size: standard.EndOfFile.max(0) as u64,
    })
}

pub(super) fn equal_name(left: &str, right: &str) -> bool {
    let left: Vec<_> = left.encode_utf16().collect();
    let right: Vec<_> = right.encode_utf16().collect();
    unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        ) == CSTR_EQUAL
    }
}

fn open_child_raw(
    parent: &File,
    name: &str,
    access: u32,
    options: u32,
    share: u32,
) -> std::result::Result<File, i32> {
    native_child(parent, name, access, options, share, FILE_OPEN)
}

fn native_child(
    parent: &File,
    name: &str,
    access: u32,
    options: u32,
    share: u32,
    disposition: u32,
) -> std::result::Result<File, i32> {
    let mut name: Vec<_> = name.encode_utf16().collect();
    let length = (name.len() * size_of::<u16>()) as u16;
    let mut name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &mut name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null_mut(),
        SecurityQualityOfService: null_mut(),
    };
    let mut handle: HANDLE = null_mut();
    let mut status_block = MaybeUninit::<IO_STATUS_BLOCK>::uninit();
    // Relative single-component open. Reparse points are opened as objects and never followed.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            status_block.as_mut_ptr(),
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        return Err(unsafe { RtlNtStatusToDosError(status) } as i32);
    }
    // NtCreateFile transferred a new owning handle on success.
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(super) fn create(parent: &File, name: &str, directory: bool) -> Result<File> {
    let options = if directory {
        FILE_DIRECTORY_FILE
    } else {
        FILE_NON_DIRECTORY_FILE
    };
    native_child(
        parent,
        name,
        FILE_READ_ATTRIBUTES,
        options,
        FILE_SHARE_READ,
        FILE_CREATE,
    )
    .map_err(io_error)
}

pub(super) fn mutation_child(parent: &File, name: &str) -> Result<File> {
    verified_child(
        parent,
        name,
        FILE_READ_ATTRIBUTES | FILE_READ_DATA | DELETE,
        0,
        FILE_SHARE_READ,
    )
}

pub(super) fn rename(source: &File, destination: &File, name: &str) -> Result<()> {
    let name: Vec<u16> = name.encode_utf16().collect();
    let name_bytes = name.len() * size_of::<u16>();
    let size = size_of::<FILE_RENAME_INFORMATION>() + name_bytes;
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let bytes = buffer.as_mut_ptr().cast::<u8>();
    let info = bytes.cast::<FILE_RENAME_INFORMATION>();
    let mut status_block = MaybeUninit::<IO_STATUS_BLOCK>::uninit();
    // The aligned allocation holds the fixed record and its trailing UTF-16 filename.
    unsafe {
        (*info).RootDirectory = destination.as_raw_handle();
        (*info).FileNameLength = name_bytes as u32;
        let filename = bytes
            .add(offset_of!(FILE_RENAME_INFORMATION, FileName))
            .cast::<u16>();
        copy_nonoverlapping(name.as_ptr(), filename, name.len());
        let status = NtSetInformationFile(
            source.as_raw_handle(),
            status_block.as_mut_ptr(),
            info.cast(),
            size as u32,
            FileRenameInformation,
        );
        if status < 0 {
            return Err(io_error(RtlNtStatusToDosError(status) as i32));
        }
    }
    Ok(())
}

pub(super) fn delete(source: &File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // The legacy disposition rejects non-empty directories in the same kernel operation.
    if unsafe {
        SetFileInformationByHandle(
            source.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(())
}

pub(super) fn child(parent: &File, name: &str, list: bool) -> Result<File> {
    let access = FILE_READ_ATTRIBUTES | if list { FILE_LIST_DIRECTORY } else { 0 };
    let options = if list { FILE_DIRECTORY_FILE } else { 0 };
    verified_child(parent, name, access, options, SHARE)
}

pub(super) fn source_child(parent: &File, name: &str) -> Result<File> {
    verified_child(
        parent,
        name,
        FILE_READ_ATTRIBUTES | FILE_READ_DATA,
        0,
        FILE_SHARE_READ,
    )
}

pub(super) fn registry_pin(root: &File) -> Result<File> {
    verified_child(
        root,
        "project.sqlite",
        FILE_READ_ATTRIBUTES | FILE_READ_DATA,
        FILE_NON_DIRECTORY_FILE,
        SHARE,
    )
}

fn verified_child(
    parent: &File,
    name: &str,
    access: u32,
    options: u32,
    share: u32,
) -> Result<File> {
    let file = open_child_raw(parent, name, access, options, share).map_err(io_error)?;
    if attributes(&file)? & REPARSE != 0 {
        return Err(files_error("reparse_point"));
    }
    // Require the exact name returned by enumeration. This also rejects NTFS short-name aliases.
    let mut buffer = vec![0u16; 512];
    loop {
        let length = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if length == 0 {
            return Err(last_error());
        }
        if length >= 32_768 {
            return Err(invalid_path());
        }
        if length >= buffer.len() {
            buffer.resize(length + 1, 0);
            continue;
        }
        let final_name = buffer[..length]
            .rsplit(|unit| *unit == u16::from(b'\\'))
            .next();
        if !final_name.is_some_and(|actual| actual.iter().copied().eq(name.encode_utf16())) {
            return Err(files_error("unsupported_entry"));
        }
        return Ok(file);
    }
}

pub(super) fn nested(directory: &File) -> Result<bool> {
    let case: FILE_CASE_SENSITIVE_INFO = query(directory, FileCaseSensitiveInfo)?;
    if case.Flags != 0 {
        return Err(files_error("unsupported_entry"));
    }
    let unverified = || files_error("project_marker_unverified");
    // Keep the same confined handle for the probe and exclude writers during the read.
    let mut marker = match open_child_raw(
        directory,
        "project.sqlite",
        FILE_READ_DATA | FILE_READ_ATTRIBUTES,
        0,
        FILE_SHARE_READ,
    ) {
        Ok(file) => file,
        Err(2 | 3) => return Ok(false),
        Err(_) => return Err(unverified()),
    };
    let details = metadata(&marker).map_err(|_| unverified())?;
    if details.directory {
        return Ok(false);
    }
    const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
    let mut header = [0; SQLITE_MAGIC.len()];
    match marker.read_exact(&mut header) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(_) => return Err(unverified()),
        Ok(()) if &header != SQLITE_MAGIC => return Ok(false),
        Ok(()) => {}
    }
    const MAX_MARKER_BYTES: u64 = 16 * 1024 * 1024;
    if !(100..=MAX_MARKER_BYTES).contains(&details.size) {
        return Err(unverified());
    }
    let mut image = vec![0; details.size as usize];
    image[..header.len()].copy_from_slice(&header);
    marker
        .read_exact(&mut image[header.len()..])
        .map_err(|_| unverified())?;
    // The in-memory probe never opens a pathname, reads a sidecar, or inspects project rows.
    let mut probe = Connection::open_in_memory().map_err(|_| unverified())?;
    probe
        .pragma_update(None, "trusted_schema", false)
        .map_err(|_| unverified())?;
    probe
        .deserialize_read_exact(MAIN_DB, image.as_slice(), image.len(), true)
        .map_err(|_| unverified())?;
    let version: i64 = probe
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| unverified())?;
    if version <= 0 {
        return Ok(false);
    }
    probe.query_row(
        "SELECT
            (SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('project','datasets')) = 2
            AND (SELECT count(*) FROM pragma_table_info('project')
                 WHERE (name='id' AND type='TEXT' AND pk=1)
                    OR (name IN ('name','created_at') AND type='TEXT' AND [notnull]=1)) = 3
            AND (SELECT count(*) FROM pragma_table_info('datasets')
                 WHERE (name='id' AND type='TEXT' AND pk=1)
                    OR (name IN ('name','path','modified_ns','fingerprint','registered_at','status') AND type='TEXT' AND [notnull]=1)
                    OR (name='size_bytes' AND type='INTEGER' AND [notnull]=1)) = 8",
        [], |row| row.get(0),
    ).map_err(|_| unverified())
}

pub(super) fn protected_identity(root: &File, name: &str) -> Result<Option<Identity>> {
    let object = match open_child_raw(
        root,
        name,
        FILE_READ_ATTRIBUTES,
        0,
        SHARE | FILE_SHARE_DELETE,
    ) {
        Ok(file) => file,
        Err(2 | 3 | 303) => return Ok(None),
        Err(code) => return Err(io_error(code)),
    };
    let basic: FILE_BASIC_INFO = query(&object, FileBasicInfo)?;
    let id: FILE_ID_INFO = query(&object, FileIdInfo)?;
    Ok(Some(Identity {
        volume: id.VolumeSerialNumber,
        file: id.FileId.Identifier,
        created: basic.CreationTime,
    }))
}

pub(super) fn pin_root(path: &Path, list: bool) -> Result<Vec<File>> {
    let mut parts = path.components();
    let drive = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(letter) => letter as char,
            _ => return Err(files_error("unsupported_volume")),
        },
        _ => return Err(files_error("unsupported_volume")),
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(files_error("unsupported_volume"));
    }
    let drive_path = format!(r"\\?\{drive}:\");
    let drive_wide: Vec<_> = drive_path.encode_utf16().chain([0]).collect();
    // DRIVE_FIXED is the local fixed-disk Win32 drive type.
    if unsafe { GetDriveTypeW(drive_wide.as_ptr()) } != 3 {
        return Err(files_error("unsupported_volume"));
    }
    let drive = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(drive_path)
        .map_err(|error: io::Error| io_error(error.raw_os_error().unwrap_or_default()))?;
    if attributes(&drive)? & REPARSE != 0 {
        return Err(files_error("unsupported_volume"));
    }
    let mut format = [0u16; 16];
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            drive.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            format.as_mut_ptr(),
            format.len() as u32,
        )
    };
    if ok == 0 || format[..5] != [78, 84, 70, 83, 0] {
        return Err(files_error("unsupported_volume"));
    }
    let mut handles = vec![drive];
    let mut parts = parts.peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(part) = part else {
            return Err(invalid_path());
        };
        let name = part.to_str().ok_or_else(invalid_path)?;
        super::validate_segment(name)?;
        let next = child(
            handles.last().unwrap(),
            name,
            list && parts.peek().is_none(),
        )?;
        if attributes(&next)? & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(files_error("stale_entry"));
        }
        handles.push(next);
    }
    if handles.len() == 1 {
        return Err(files_error("unsupported_volume"));
    }
    Ok(handles)
}

pub(super) fn enumerate(
    directory: &File,
    mut visit: impl FnMut(&[u16], u32) -> Result<bool>,
) -> Result<()> {
    // The buffer is aligned for the variable-length directory records.
    let mut buffer = [0u64; 4096];
    let size = size_of::<[u64; 4096]>();
    let base = buffer.as_mut_ptr().cast::<u8>();
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        let success = unsafe {
            GetFileInformationByHandleEx(directory.as_raw_handle(), class, base.cast(), size as u32)
        };
        if success == 0 {
            return if unsafe { GetLastError() } == 18 {
                Ok(())
            } else {
                Err(last_error())
            };
        }
        class = FileFullDirectoryInfo;
        let mut offset = 0;
        loop {
            let name_offset = offset + offset_of!(FILE_FULL_DIR_INFO, FileName);
            if name_offset > size {
                return Err(files_error("filesystem_error"));
            }
            let read =
                |field: usize| unsafe { base.add(offset + field).cast::<u32>().read_unaligned() };
            let next = read(offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset)) as usize;
            let bytes = read(offset_of!(FILE_FULL_DIR_INFO, FileNameLength)) as usize;
            let flags = read(offset_of!(FILE_FULL_DIR_INFO, FileAttributes));
            let record_end = if next == 0 { size } else { offset + next };
            if record_end > size || bytes == 0 || bytes % 2 != 0 || name_offset + bytes > record_end
            {
                return Err(files_error("filesystem_error"));
            }
            // FileName stores exactly FileNameLength bytes and has no terminating NUL.
            let name = unsafe {
                std::slice::from_raw_parts(base.add(name_offset).cast::<u16>(), bytes / 2)
            };
            if name != [46] && name != [46, 46] && !visit(name, flags)? {
                return Ok(());
            }
            if next == 0 {
                break;
            }
            if next % align_of::<u64>() != 0 {
                return Err(files_error("filesystem_error"));
            }
            offset = record_end;
        }
    }
}
