use std::{collections::VecDeque, env::args, str::FromStr};

#[derive(Debug, Clone, Copy)]
enum ArgType {
    Handled,
    Pending,
    UserSpace,
}

#[derive(Debug)]
pub enum ArgMatch<'a> {
    Short(&'a str),
    Long(&'a str),
    Either { short: &'a str, long: &'a str },
}

#[derive(Debug, Clone)]
pub struct ParamQueue<'a> {
    params: VecDeque<&'a str>,
}

#[derive(Debug)]
pub struct ParamParser {
    args: Vec<(String, ArgType)>,
}

impl<'a> ParamQueue<'a> {
    pub fn new() -> Self {
        Self {
            params: VecDeque::new(),
        }
    }

    pub fn put(&mut self, param: &'a str) {
        self.params.push_back(param);
    }

    pub fn pop(&mut self) -> Option<&str> {
        self.params.pop_front()
    }

    pub fn pop_parse<T: FromStr>(&mut self) -> Option<Result<T, T::Err>> {
        Some(self.pop()?.parse())
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    pub fn len(&self) -> usize {
        self.params.len()
    }
}

impl<'a> ArgMatch<'a> {
    pub fn short(value: &'a str) -> Self {
        Self::Short(value)
    }

    pub fn long(value: &'a str) -> Self {
        Self::Long(value)
    }

    pub fn either(short: &'a str, long: &'a str) -> Self {
        Self::Either { short, long }
    }
}

impl<T: AsRef<str>> PartialEq<T> for ArgMatch<'_> {
    fn eq(&self, other: &T) -> bool {
        let s = other.as_ref();
        match self {
            ArgMatch::Short(x) if s.len() > 0 && &s[1..] == *x => true,
            ArgMatch::Long(x) if s.len() > 1 && &s[2..] == *x => true,
            ArgMatch::Either { short, long } => {
                ArgMatch::Short(short) == s || ArgMatch::Long(long) == s
            }
            _ => false,
        }
    }
}

impl ParamParser {
    pub fn new() -> Self {
        Self {
            args: args()
                .enumerate()
                .map(|(index, it)| {
                    if index == 0 {
                        (it, (ArgType::Handled))
                    } else {
                        (it, (ArgType::Pending))
                    }
                })
                .collect(),
        }
    }

    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        Self {
            args: args.into_iter().map(|it| (it, ArgType::Pending)).collect(),
        }
    }

    pub fn is_passed<'a>(&mut self, arg_match: ArgMatch<'a>) -> bool {
        for (arg, ty) in self.args.iter_mut() {
            if arg == "--" {
                *ty = ArgType::UserSpace;
                return false;
            } else if arg_match == arg {
                *ty = ArgType::Handled;
                return true;
            }
        }
        false
    }

    pub fn get_param<'a>(&mut self, arg_match: ArgMatch<'a>) -> Option<&str> {
        let mut i = 0;
        let size = self.args.len();
        while let Some((arg, ty)) = self.args.get_mut(i) {
            if arg == "--" {
                *ty = ArgType::UserSpace;
                return None;
            }
            if arg_match == arg && i + 1 < size {
                *ty = ArgType::Handled;
                let (arg, ty) = &mut self.args[i + 1];
                *ty = ArgType::Handled;
                return Some(&*arg);
            }
            i += 1;
        }
        None
    }

    #[inline]
    pub fn parse_param<'a, T>(&mut self, arg_match: ArgMatch<'a>) -> Option<Result<T, T::Err>>
    where
        T: FromStr,
    {
        Some(self.get_param(arg_match)?.parse())
    }

    pub fn as_queue(&mut self) -> ParamQueue<'_> {
        let mut queue = ParamQueue::new();
        let mut is_user_space = false;

        for (arg, ty) in self
            .args
            .iter_mut()
            .skip_while(|(_, ty)| matches!(ty, ArgType::Handled))
        {
            if is_user_space {
                *ty = ArgType::Handled;
                queue.put(&*arg);
            } else if matches!(ty, ArgType::UserSpace) {
                is_user_space = true;
            } else if arg.starts_with('-') {
            } else {
                *ty = ArgType::Handled;
                queue.put(&*arg);
            }
        }

        queue
    }

    pub fn as_pending_queue(&self) -> ParamQueue<'_> {
        let mut queue = ParamQueue::new();

        for (arg, ty) in &self.args {
            if matches!(ty, ArgType::Pending) {
                queue.put(&arg)
            }
        }

        queue
    }

    pub fn is_pending(&self) -> bool {
        self.args.iter().any(|it| matches!(it.1, ArgType::Pending))
    }
}
