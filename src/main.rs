use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{ForkResult, Pid, chdir, execvp, fork};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd; // fd = file descrpitor
struct Command {
    input: Option<String>,
    output: Option<String>,
    args: Vec<String>,
    append: bool, //where ttrue = yeah, append and false = no, overwrite
    method: RunAs,
    pipe_to_next: bool,
}
#[derive(PartialEq)]
enum RunAs {
    Always,
    OnSuccess,
    OnFailure,
}
#[derive(PartialEq)]
enum WPStatus {
    //waitpid status enum
    Success,
    Failure,
}
fn parse(tokens: Vec<String>) -> Vec<Command> {
    let mut cmd_vec: Vec<Command> = Vec::new();
    let mut cmd = Command {
        input: None,
        output: None,
        args: Vec::new(),
        append: false,
        method: RunAs::Always,
        pipe_to_next: false,
    };

    let mut iter = tokens.into_iter();
    while let Some(tok) = iter.next() {
        match tok.as_str() {
            "<" => {
                cmd.input = iter.next();
            }
            ">" => {
                cmd.output = iter.next();
                cmd.append = false;
            }
            ">>" => {
                cmd.output = iter.next();
                cmd.append = true;
            }
            ";" => {
                cmd_vec.push(cmd);
                cmd = Command {
                    input: None,
                    output: None,
                    args: Vec::new(),
                    append: false,
                    method: RunAs::Always,
                    pipe_to_next: false,
                };
            }
            "&&" => {
                cmd_vec.push(cmd);
                cmd = Command {
                    input: None,
                    output: None,
                    args: Vec::new(),
                    append: false,
                    method: RunAs::OnSuccess,
                    pipe_to_next: false,
                };
            }
            "||" => {
                cmd_vec.push(cmd);
                cmd = Command {
                    input: None,
                    output: None,
                    args: Vec::new(),
                    append: false,
                    method: RunAs::OnFailure,
                    pipe_to_next: false,
                };
            }
            "|" => {
                cmd.pipe_to_next = true;
                cmd_vec.push(cmd);
                cmd = Command {
                    input: None,
                    output: None,
                    args: Vec::new(),
                    append: false,
                    method: RunAs::Always,
                    pipe_to_next: false,
                };
            }
            _ => {
                cmd.args.push(tok);
            }
        }
    }
    cmd_vec.push(cmd); //push again cuz at the end of echo a ; echo b there is a ; so it never gets pushed sp we need to puhs it again and in bash u dont enter echo a; cuz a thing doesnt end in ; so its a weird guarentee but ok
    cmd_vec
}
fn tokenize(s: &str) -> Vec<String> {
    let mut vec: Vec<String> = Vec::new();
    let mut dq = false; //in double quotes
    let mut sq = false; //in single quotes

    let mut current = String::new();

    for c in s.chars() {
        match c {
            '"' => {
                if sq {
                    current.push(c);
                } else {
                    dq = !dq
                }
            }

            '\'' => {
                if dq {
                    current.push(c);
                } else {
                    sq = !sq
                }
            }

            c if c.is_whitespace() && !dq && !sq => {
                if !current.is_empty() {
                    vec.push(current);
                    current = String::new();
                }
            }
            _ => current.push(c),
        }
    }

    if !current.is_empty() {
        vec.push(current);
    }
    vec
}

fn main() {
    //  let mut output: Option<String> = None;
    'mainloop: loop {
        print!("> ");
        io::stdout().flush().unwrap();

        let mut line = String::new();
        if io::stdin().read_line(&mut line).unwrap() == 0 {
            break;
        }

        let cmds = parse(tokenize(&line));
        let mut status = WPStatus::Success;
        let mut previous_fd: Option<i32> = None;
        let mut pid_vec: Vec<Pid> = Vec::new();
        for cmd in cmds {
            if cmd.method == RunAs::OnSuccess && status == WPStatus::Failure {
                continue;
            }
            if cmd.method == RunAs::OnFailure && status != WPStatus::Failure {
                continue;
            }
            let mut args: Vec<CString> = cmd
                .args
                .into_iter()
                .map(|s| CString::new(s).unwrap())
                .collect();

            if args.is_empty() {
                continue; // only enter
            } //run before any alias stuf or smth

            if args[0].as_bytes() == b"ls" {
                args.push(CString::new("--color=auto").unwrap());
            }
            if args[0].as_bytes() == b"exit" {
                break 'mainloop;
            }
            if args[0].as_bytes() == b"cd" {
                if let Some(arg) = args.get(1) {
                    if let Err(e) = chdir(arg.as_c_str()) {
                        eprintln!("cd: {e}");
                        status = WPStatus::Failure;
                    } else {
                        status = WPStatus::Success
                    };
                } else {
                    if let Err(e) = chdir(std::env::var("HOME").unwrap().as_str()) {
                        eprintln!("cd: {e}");
                        status = WPStatus::Failure;
                    } else {
                        status = WPStatus::Success;
                    }
                }
                continue;
            }
            //let mut file:_ ;
            let mut fds = [0i32; 2];
            if cmd.pipe_to_next {
                unsafe { libc::pipe(fds.as_mut_ptr()) };
            }
            match unsafe { fork() }.unwrap() {
                ForkResult::Child => {
                    if let Some(fd) = previous_fd {
                        unsafe {
                            libc::dup2(fd, 0);
                            libc::close(fd);
                        }
                    }
                    if cmd.pipe_to_next {
                        unsafe {
                            libc::dup2(fds[1], 1);
                            libc::close(fds[1]);
                            libc::close(fds[0]);
                        }
                    }

                    if let Some(path) = &cmd.output {
                        if !cmd.append {
                            let file = match File::create(path) {
                                Ok(f) => f,
                                Err(e) => {
                                    eprintln!("{path}: {e}");
                                    std::process::exit(1);
                                }
                            };
                            unsafe { libc::dup2(file.as_raw_fd(), 1) };
                            drop(file);
                        } else {
                            let file = match std::fs::OpenOptions::new()
                                .append(true)
                                .create(true)
                                .open(path)
                            {
                                Ok(f) => f,
                                Err(e) => {
                                    eprintln!("{path}: {e}");
                                    std::process::exit(1);
                                }
                            };
                            unsafe { libc::dup2(file.as_raw_fd(), 1) };
                            drop(file);
                        }
                    }
                    if let Some(path) = &cmd.input {
                        let file = match File::open(path) {
                            Ok(f) => f,
                            Err(e) => {
                                eprintln!("{path}: {e}");
                                std::process::exit(1);
                            }
                        };
                        unsafe { libc::dup2(file.as_raw_fd(), 0) };
                        drop(file);
                    }
                    let err = execvp(&args[0], &args).unwrap_err();
                    eprintln!("{}: {err}", args[0].to_string_lossy());
                    std::process::exit(127); //127 = cmd not fonud
                }
                ForkResult::Parent { child } => {
                    pid_vec.push(child);

                    if let Some(fd) = previous_fd {
                        unsafe {
                            libc::close(fd);
                        }
                    }
                    if cmd.pipe_to_next {
                        unsafe {
                            libc::close(fds[1]);
                            previous_fd = Some(fds[0]);
                        }
                    } else {
                        previous_fd = None;
                    }

                    if !cmd.pipe_to_next {
                        for pid in pid_vec.drain(..) {
                            match waitpid(pid, None) {
                                Ok(WaitStatus::Exited(_, 0)) => {
                                    status = WPStatus::Success;
                                }

                                _ => {
                                    status = WPStatus::Failure;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
